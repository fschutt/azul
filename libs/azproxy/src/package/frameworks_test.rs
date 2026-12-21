use std::fs;

use azlin_sdt::{
    pattern::Pattern,
    sitemeta::{self, Mode, Options},
    Limits as SdtLimits,
};

use super::*;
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
        site_key: KEY,
        walk: WalkLimits::default(),
        scan: ScanLimits::default(),
        history: false,
        private_dir: None,
        filter_repo: false,
        lenient: false, fix_history: false,
    })
    .unwrap();
    assert_eq!(outcome.refusals, [], "{}", report::text(&outcome));
    let text = fs::read_to_string(outcome.build_dir.join("sdt.toml")).unwrap();
    let meta = sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: env!("CARGO_PKG_VERSION").to_string() }, &SdtLimits::default()).unwrap_or_else(|error| panic!("{error}\n{text}"));
    (outcome, meta, repo)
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
    let htaccess = format!("<FilesMatch \"\\.(engine|inc|module)$|^(\\..*)$\">\n  Require all denied\n</FilesMatch>\n{FRONT}RewriteCond %{{REQUEST_FILENAME}}\\.gz -s\nRewriteRule ^(.*)\\.css $1\\.css\\.gz [QSA]\nRequestHeader unset Proxy\n");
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
    assert_eq!(meta.routes.preview_only, ["/update.php", "/authorize.php"]);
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
    assert_eq!(meta.routes.preview_only, ["/update.php", "/core/authorize.php", "/core/rebuild.php", "/core/install.php"], "a site without settings can be installed by its owner");
    let settings = built(&outcome, "web/sites/default/settings.php");
    assert!(settings.contains("'password' => getenv('DB_PASSWORD')") && settings.contains("$settings['hash_salt'] = getenv('APP_SECRET');") && settings.contains("'/data/private/php'"), "{settings}");
    let router = built(&outcome, "web/azrun-router.php");
    assert!(router.contains("$azScripts = ['/index.php', '/update.php',"), "{router}");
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
    assert!(meta.limits.iter().any(|rule| rule.pattern == "/administrator/index.php"));
    assert!(meta.routes.preview_only.is_empty());
}

#[test]
fn phpbb_3_3_with_and_without_its_settings() {
    let files = [
        ("phpBB3/index.php", "<?php\n"),
        ("phpBB3/app.php", "<?php\n"),
        ("phpBB3/viewtopic.php", "<?php\n"),
        ("phpBB3/install/app.php", "<?php\n"),
        ("phpBB3/includes/constants.php", "<?php\n@define('PHPBB_VERSION', '3.3.16');\n"),
        ("phpBB3/styles/prosilver/style.cfg", "x\n"),
        ("phpBB3/cache/.htaccess", "<IfModule mod_authz_core.c>\nRequire all denied\n</IfModule>\n"),
        ("phpBB3/config.php", ""),
    ];
    let (outcome, meta, _repo) = package("pkg-phpbb", &files);
    assert_eq!(place_of(&outcome), ("phpBB 3.3.16".into(), "phpBB3", ""));
    assert_eq!(meta.routes.preview_only, ["/install/*"]);
    assert!(built(&outcome, "config.php").contains("$dbpasswd = getenv('DB_PASSWORD');"), "an empty settings file is written");
    assert!(outcome.rules.fronts.iter().any(|front| front.dir == "/" && front.script == "/app.php"));
    assert_eq!(meta.routes.deny.iter().filter(|pattern| *pattern == "/cache/*").count(), 1);
    let mut set_up = files;
    set_up[7].1 = "<?php\n$dbms = 'phpbb\\\\db\\\\driver\\\\mysqli';\n$dbpasswd = getenv('DB_PASSWORD');\n";
    let (outcome, meta, _repo) = package("pkg-phpbb-set-up", &set_up);
    assert!(is_denied(&meta, "/install/app.php") && meta.package.exclude.contains(&"install/*".to_string()), "phpBB closes the board while install/ is there");
    assert_eq!(built(&outcome, "config.php"), set_up[7].1);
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
            (".env.example", "APP_KEY=\nSTRIPE_KEY=\nMAIL_HOST=127.0.0.1\n"),
        ],
    );
    assert_eq!(place_of(&outcome), ("Laravel".into(), "", "public"));
    let run = meta.run.as_ref().unwrap();
    assert_eq!(run.mounts.iter().map(|mount| mount.guest.as_str()).collect::<Vec<_>>(), ["/app", "/data/storage", "/data/cache"]);
    assert!(run.env.contains(&("DB_DATABASE".to_string(), "site".to_string())));
    assert!(built(&outcome, "bootstrap/app.php").contains("    $app->useStoragePath(getenv('LARAVEL_STORAGE_PATH'));\n}\nreturn $app;"));
    assert!(built(&outcome, "azrun-start.php").contains("'/data/storage/framework/views'"));
    assert!(outcome.warnings.iter().any(|warning| warning.ends_with("does not have yet: STRIPE_KEY, MAIL_HOST")), "{:?}", outcome.warnings);
    assert!(built(&outcome, "public/azrun-router.php").contains("$azScripts = ['/index.php'];"));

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
    assert!(built(&outcome, "azrun-start.php").contains("['disable_dotenv' => true]"));
}

#[test]
fn a_rule_of_the_owner_in_the_stock_htaccess_is_still_refused() {
    let repo = fixture("pkg-joomla-own", &[("index.php", "<?php\n"), ("administrator/index.php", "<?php\n"), ("libraries/src/Version.php", "<?php\n"), (".htaccess", "RewriteEngine On\nRewriteCond %{QUERY_STRING} ^id=7$\nRewriteRule ^old$ /new [R=301,L]\n")]);
    let request = Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history: false, private_dir: None, filter_repo: false, lenient: false, fix_history: false };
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
fn stock_code_and_env_files_that_stay_here_do_not_stop_a_package() {
    let value = ["Zq81", "Lm2pXr"].concat();
    let core = format!("<?php\n$password = '{value}';\n");
    let env = format!("DB_PASSWORD={value}\n");
    let version = ("wp-includes/version.php", "<?php\n");
    let (outcome, _, _repo) = package("pkg-wp-own", &[("wp-load.php", "<?php\n"), ("index.php", "<?php\n"), version, ("wp-includes/pass.php", &core), (".env", &env), (".gitignore", "/.env\n")]);
    assert_eq!(outcome.detection.framework, Framework::WordPress);
    let report = fs::read_to_string(outcome.out_dir.join("report.txt")).unwrap();
    assert!(report.contains("wp-includes/pass.php:2 password") && report.contains(".env:1 password") && !report.contains(&value), "{report}");
    let repo = fixture("pkg-wp-theirs", &[("wp-load.php", "<?php\n"), version, ("wp-content/themes/mine/pass.php", &core), (".env", &env)]);
    let request = Request { repo: repo.path(), host: "cms.example.test", overlay: None, secret_ok: &[], sql: SqlMode::Text, site_key: KEY, walk: WalkLimits::default(), scan: ScanLimits::default(), history: false, private_dir: None, filter_repo: false, lenient: false, fix_history: false };
    let refused = prepare(&request).unwrap().refusals;
    assert!(refused.len() == 1 && refused[0].text.starts_with("3 secrets that look live: .env:0"), "{refused:?}");
}

#[test]
fn names_of_an_env_file_without_values() {
    assert_eq!(env_names(b"# c\nA=1\nexport B_2=x=y\nbad name=1\nA=2\n=3\nnoequals\n"), ["A", "B_2"]);
}
