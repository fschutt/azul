use azlin_sdt::{
    pack::{self, FixedLedger},
    pack_walk::{walk, Excludes},
    sitefile, FileSource, OwnerKeys, Suite,
};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;
use serde_json::Value;

use super::*;

const PROGRAM: &str = "0.3.0";

fn put(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// The parts are there.
#[derive(Debug)]
struct Here(Parts);

impl PartsSource for Here {
    fn parts(&self) -> azlin_sdt::Result<Answer> {
        Ok(Answer::Parts(Box::new(self.0.clone())))
    }
}

/// A runtime of a few bytes.
fn kit(dir: &Path) -> Kit {
    let mut sums = String::new();
    for name in KIT_FILES {
        put(dir, name, &format!("the bytes of {name}"));
        sums.push_str(&format!("{}  {name}\n", hex(&sha256(format!("the bytes of {name}").as_bytes()))));
    }
    put(dir, "SHA256SUMS", &sums);
    Kit::read(dir).unwrap()
}

fn site_file(more: &str) -> String {
    format!(
        r#"{{ "format": 3, "site": {{ "name": "P", "hosts": ["p.test"], "kind": "php", "php": {{ "runs": "browser", "env": ["TZ", "KEY"] }} }}, "package": {{ "root": "app" }},
  "run": {{ "runtime": {{ "tool": "php", "version": "8.3.38", "sha256": "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c" }},
    "command": ["php", "-c", "/app/azrun.ini", "-S", "127.0.0.1:${{PORT}}", "-t", "/app", "/app/azrun-router.php"], "workdir": "/app", "secrets": ["KEY"],
    "env": {{ "TZ": "UTC", "KEY": "${{secret:KEY}}", "DB_USER": "root" }}, "mounts": [{{ "guest": "/app", "from": "tree" }}, {{ "guest": "/data/up", "persist": "up", "quota_mb": 8 }}] }}{more} }}"#
    )
}

const ROUTES: &str = r#", "routes": { "deny": ["/config/*", "/azrun-*"], "static": ["/css/*", "/wp-includes/*", "/wp-content/themes/*"] }, "pages": [{ "match": "/admin/*", "runs": "server" }], "relay": {}"#;

/// What the packager makes for a person who says yes to the list of what goes out. The tests of WordPress look at what would go out;
/// `a_cms_stays_on_the_server` looks at the packager as it is.
fn add(dir: &Path, text: &str, public: &[String]) -> azlin_sdt::Result<Added> {
    match package(dir, text, public, &[], None, true) {
        Err(refused) if refused.code == "sdt-pack-public-code" => package(dir, text, public, &[], Some(&code_in(&refused)), true),
        other => other,
    }
}

/// The answer that a refusal asks for.
fn code_in(refused: &SdtError) -> String {
    assert_eq!(refused.code, "sdt-pack-public-code", "{refused}");
    refused.detail.rsplit(' ').next().unwrap().to_string()
}

fn package(dir: &Path, text: &str, public: &[String], statements: &[String], agreed: Option<&str>, settings_table_ok: bool) -> azlin_sdt::Result<Added> {
    put(dir, sitefile::FILE, text);
    let meta = sitefile::parse(text, PROGRAM).unwrap_or_else(|error| panic!("{error}\n{text}")).meta;
    let found = walk(&dir.join("app"), &Excludes::default(), &[], &SdtLimits::default()).unwrap();
    let source = Here(Parts { kit: kit(&dir.join("kit")), statements: statements.to_vec() });
    BrowserPhp { source: &source, public, settings_table_ok, agreed }.add(&meta, &found.files, &BTreeMap::from([("/css/a.css".to_string(), 2)]), &SdtLimits::default())
}

/// The names in the archive, with the bytes of the ones that are in it.
fn read(added: &Added) -> BTreeMap<String, Option<String>> {
    let pak = &added.files.iter().find(|file| file.path.ends_with(".pak")).expect("an archive").bytes;
    let end = pak.iter().position(|&byte| byte == b'\n').unwrap();
    let size: usize = std::str::from_utf8(&pak[..end]).unwrap().strip_prefix("AZLPAK1 ").unwrap().parse().unwrap();
    let list = std::str::from_utf8(&pak[end + 1..=end + size]).unwrap();
    let data = &pak[end + 1 + size..];
    let mut lines = list.lines();
    assert_eq!(lines.next(), Some("1767225600"));
    let mut out = BTreeMap::new();
    for line in lines {
        let mut words = line.splitn(3, ' ');
        let (size, offset, path) = (words.next().unwrap().parse::<usize>().unwrap(), words.next().unwrap(), words.next().unwrap());
        let bytes = offset.parse::<usize>().ok().map(|offset| String::from_utf8_lossy(&data[offset..offset + size]).into_owned());
        assert!(out.insert(path.to_string(), bytes).is_none(), "{path} is there twice");
    }
    out
}

/// The scripts that lie beside the archive.
fn beside(added: &Added) -> Vec<&str> {
    let archive = added.files.iter().find(|file| file.path.ends_with(".pak")).unwrap().path.trim_end_matches(".pak");
    added.files.iter().filter_map(|file| file.path.strip_prefix(archive)?.strip_prefix('/')).collect()
}

fn says(added: &Added, part: &str) {
    assert!(added.warnings.iter().any(|warning| warning.contains(part)), "{part:?} is not in {:#?}", added.warnings);
}

/// A small site of its own: pages, code they load, an admin area, settings with a password, data.
fn small(dir: &Path) {
    for (path, text) in [
        ("index.php", "<?php require __DIR__ . '/lib/start.php'; include 'pages/' . $page . '.php';"),
        ("about.php", "<?php require_once dirname(__FILE__) . '/lib/start.php';"),
        ("lib/start.php", "<?php spl_autoload_register(function ($c) { include __DIR__ . '/classes/' . $c . '.php'; });"),
        ("lib/classes/Cart.php", "<?php class Cart {}"),
        ("pages/home.php", "<?php echo 'home';"),
        ("admin/index.php", "<?php echo 'admin';"),
        ("config/db.php", "<?php $db_password = 'Kq7vR2xLm9Tz4w';"),
        ("cron/sync.php", "<?php // nobody includes this"),
        ("data/users.json", "[{\"mail\":\"a@b.test\"}]"),
        ("views/page.twig", "{{ a }}"),
        ("vendor/composer/autoload_real.php", "<?php"),
        ("vendor/acme/x/src/X.php", "<?php class X {} curl_init();"),
        ("css/a.css", "a{}"),
        ("logo.png", "png"),
        ("azrun.ini", "; settings\nmemory_limit = 192M\nerror_log = /dev/stderr\nopen_basedir = /app\nauto_prepend_file = /app/azrun-start.php\ndate.timezone = \"Europe/Berlin\"\n"),
        ("azrun-start.php", "<?php // old functions"),
        ("azrun-router.php", "<?php return false;"),
        ("azrun-backup.php", "<?php // only on the server"),
    ] {
        put(&dir.join("app"), path, text);
    }
}

#[test]
fn only_what_the_pages_reach_goes_out() {
    let dir = TempDir::new("azproxy-browser");
    small(dir.path());
    let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    let archive = read(&added);
    let here: Vec<&str> = archive.iter().filter(|(_, bytes)| bytes.is_some()).map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        here,
        [
            ".azl/prelude.php", ".azl/site.json", "about.php", "azrun-router.php", "azrun-start.php", "index.php", "lib/classes/Cart.php", "lib/start.php", "pages/home.php", "vendor/acme/x/src/X.php", "vendor/composer/autoload_real.php",
            "views/page.twig"
        ]
    );
    assert_eq!(archive["css/a.css"], None, "a file that a visitor gets anyway is only named");
    let pak = &added.files.iter().find(|file| file.path.ends_with(".pak")).unwrap().bytes;
    assert!(String::from_utf8_lossy(pak).contains("\n2 - css/a.css\n"), "with the size of what goes out, 2 of its 3 bytes in the folder");
    assert_eq!(archive.len(), here.len() + 1, "{:?}", archive.keys());
    says(&added, "admin/index.php");
    says(&added, "cron/sync.php");
    says(&added, "1 files may be data of the site, so they stay on the server: data/users.json");
    assert!(!format!("{:?}", added.warnings).contains("Kq7v"));
    assert_eq!(archive[".azl/prelude.php"].as_deref().unwrap().lines().last(), Some("require '/app/azrun-start.php';"));
    let site: Value = serde_json::from_str(archive[".azl/site.json"].as_deref().unwrap()).unwrap();
    assert_eq!((site["root"].as_str(), site["docroot"].as_str(), site["router"].as_str()), (Some("/app"), Some("/app"), Some("/app/azrun-router.php")));
    assert_eq!((site["env"].clone(), site["secrets"].clone()), (json!({ "TZ": "UTC" }), json!(["KEY"])), "DB_USER is not named, and the value of a secret is nowhere");
    assert_eq!((site["ini"].clone(), site["writable"].clone()), (json!({ "date.timezone": "Europe/Berlin", "memory_limit": "192M" }), json!(["/data/up"])));
    assert!(site["compile"].as_array().unwrap().contains(&json!("/app/lib/start.php")));
}

#[test]
fn a_file_with_a_secret_stays_and_its_value_goes_nowhere() {
    let dir = TempDir::new("azproxy-browser-secret");
    small(dir.path());
    put(&dir.path().join("app"), "index.php", "<?php require 'config/db.php';");
    let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    says(&added, "config/db.php:1 holds a password: the file stays on the server");
    assert!(!read(&added).contains_key("config/db.php") && added.files.iter().all(|file| !azlin_sdt::browser_check::holds(&file.bytes, b"Kq7vR2xLm9Tz4w")));
    let named = ["config/db.php:1".to_string()];
    assert!(read(&add(dir.path(), &site_file(ROUTES), &named).unwrap()).contains_key("config/db.php"), "the person says that it is public by design");
    // The same value in a place where no rule finds it.
    put(&dir.path().join("app"), "lib/start.php", "<?php // see Kq7vR2xLm9Tz4w");
    let error = add(dir.path(), &site_file(ROUTES), &[]).unwrap_err();
    assert_eq!(error.code, "sdt-pack-secret");
    assert!(error.detail.starts_with("lib/start.php holds the value of a secret") && !error.detail.contains("Kq7v"), "{error}");
}

/// The least of a WordPress: the way from `index.php` to a theme, one plugin, and what must stay.
fn wordpress(dir: &Path) {
    for (path, text) in [
        ("index.php", "<?php define('WP_USE_THEMES', true); require __DIR__ . '/wp-blog-header.php';"),
        ("wp-blog-header.php", "<?php require_once __DIR__ . '/wp-load.php'; require_once ABSPATH . WPINC . '/template-loader.php';"),
        ("wp-load.php", "<?php require_once ABSPATH . 'wp-config.php';"),
        ("wp-config.php", "<?php\ndefine( 'DB_NAME', 'shop_live' );\ndefine('DB_USER', 'shop');\ndefine('DB_PASSWORD', 'Kq7vR2xLm9Tz4w');\ndefine('WP_HOME', 'https://p.test');\ndefine('MULTISITE', false);\ndefine('SMTP_RELAY', 'mail.internal');\ndefine('AUTH_KEY', 'put your unique phrase here');\n$table_prefix = 'shop_';\nrequire_once ABSPATH . 'wp-settings.php';\n"),
        ("wp-settings.php", "<?php require ABSPATH . WPINC . '/version.php'; require ABSPATH . WPINC . '/block-patterns.php'; require ABSPATH . 'wp-admin/includes/plugin.php'; require ABSPATH . 'wp-admin/includes/file.php';"),
        ("wp-mail.php", "<?php // not a page of the browser"),
        ("wp-admin/index.php", "<?php"),
        ("wp-admin/includes/plugin.php", "<?php"),
        ("wp-admin/includes/file.php", "<?php"),
        ("wp-includes/version.php", "<?php $wp_version = '7.2';"),
        ("wp-includes/default-constants.php", "<?php define( 'WP_DEFAULT_THEME', 'ipsum' );"),
        ("wp-includes/template-loader.php", "<?php"),
        ("wp-includes/block-patterns.php", "<?php foreach ($names as $name) { register($name, require __DIR__ . '/block-patterns/' . $name . '.php'); }"),
        ("wp-includes/block-patterns/query.php", "<?php return [];"),
        ("wp-includes/rare.php", "<?php"),
        ("wp-includes/theme.json", "{}"),
        ("wp-includes/css/x.css", "x{}"),
        ("wp-content/themes/ipsum/functions.php", "<?php"),
        ("wp-content/themes/ipsum/templates/index.html", "<!-- wp:query /-->"),
        ("wp-content/themes/twentytwenty/functions.php", "<?php"),
        ("wp-content/plugins/shop/shop.php", "<?php\n/* Plugin Name: Shop */\nrequire plugin_dir_path(__FILE__) . 'inc/a.php'; imagecreatetruecolor(1, 1);"),
        ("wp-content/plugins/shop/inc/a.php", "<?php"),
        ("wp-content/object-cache.php", "<?php"),
        ("azrun.ini", "memory_limit = 192M\n"),
        ("azrun-router.php", "<?php return false;"),
    ] {
        put(&dir.join("app"), path, text);
    }
}

#[test]
fn a_wordpress_goes_out_without_its_admin_area_its_password_and_its_drop_ins() {
    let dir = TempDir::new("azproxy-browser-wp");
    wordpress(dir.path());
    let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    let archive = read(&added);
    let here: Vec<&str> = archive.iter().filter(|(_, bytes)| bytes.is_some()).map(|(path, _)| path.as_str()).collect();
    assert_eq!(
        here,
        [
            ".azl/prelude.php", ".azl/site.json", "azrun-router.php", "index.php", "wp-admin/includes/plugin.php", "wp-blog-header.php", "wp-config.php", "wp-content/plugins/shop/inc/a.php", "wp-content/plugins/shop/shop.php",
            "wp-content/themes/ipsum/functions.php", "wp-content/themes/ipsum/templates/index.html", "wp-includes/block-patterns.php", "wp-includes/block-patterns/query.php", "wp-includes/template-loader.php", "wp-includes/version.php",
            "wp-load.php", "wp-settings.php"
        ]
    );
    // By name: the rest of WordPress, for a page that asks.
    assert_eq!(beside(&added), ["wp-admin/includes/file.php", "wp-content/themes/twentytwenty/functions.php", "wp-includes/default-constants.php", "wp-includes/rare.php"]);
    for path in ["wp-includes/css/x.css", "wp-includes/theme.json"] {
        assert_eq!(archive[path], None, "{path} has an address of its own");
    }
    for path in ["wp-admin/index.php", "wp-content/object-cache.php", "wp-mail.php"] {
        assert!(!archive.contains_key(path), "{path}");
    }
    let config = archive["wp-config.php"].as_deref().unwrap();
    for part in ["$table_prefix = 'shop_';", "define('WP_HOME', 'https://p.test');", "define('MULTISITE', false);", "define('DB_CHARSET', 'utf8mb4');", "bin2hex(random_bytes(32))"] {
        assert!(config.contains(part), "{part} is not in\n{config}");
    }
    assert!(!config.contains("shop_live") && !config.contains("Kq7v") && !config.contains("internal"), "{config}");
    says(&added, "the browser gets a wp-config.php that is written new, without SMTP_RELAY");
    says(&added, "wp-content/plugins/shop uses gd, which PHP in a browser does not have");
    assert!(archive[".azl/prelude.php"].as_deref().unwrap().contains("function wp_create_nonce"));
    assert_eq!(added.prepend.as_deref(), Some("/app/_azl/prepend.php"));
}

#[test]
fn a_cms_stays_on_the_server() {
    let platforms: [(&str, &[&str]); 8] = [
        ("WordPress", &["wp-includes/version.php"]),
        ("WordPress", &["blog/wp-includes/version.php", "blog/wp-config.php"]),
        ("WordPress", &["web/wp/wp-includes/version.php", "web/wp-config.php"]),
        ("Drupal", &["includes/bootstrap.inc", "modules/system/system.module"]),
        ("Drupal", &["includes/bootstrap.inc", "modules/system/system.module", "includes/database/database.inc"]),
        ("Drupal", &["core/lib/Drupal.php"]),
        ("Joomla", &["libraries/src/Version.php", "administrator/index.php"]),
        ("phpBB", &["forum/includes/constants.php", "forum/viewtopic.php", "forum/styles/prosilver/style.cfg", "forum/index.php"]),
    ];
    for (name, marks) in platforms {
        let dir = TempDir::new("azproxy-browser-cms");
        let app = dir.path().join("app");
        put(&app, "index.php", "<?php");
        put(&app, "azrun.ini", "");
        put(&app, "azrun-router.php", "<?php return false;");
        for mark in marks {
            put(&app, mark, "<?php");
        }
        let added = package(dir.path(), &site_file(ROUTES), &[], &[], None, false).unwrap();
        assert!(added.files.is_empty() && added.prepend.is_none(), "{name}: {:?}", added.files.iter().map(|file| &file.path).collect::<Vec<_>>());
        says(&added, &format!("the PHP of this site runs on the server: every page of {name} reads all its settings from the database"));
    }
}

#[test]
fn a_password_that_looks_like_a_word_is_in_no_wp_config_of_a_browser() {
    let dir = TempDir::new("azproxy-browser-wp-word");
    wordpress(dir.path());
    put(&dir.path().join("app"), "wp-config.php", "<?php define('DB_PASSWORD', 'sommer'); $ftp = 'geheim'; $table_prefix = 'wp_'; require_once ABSPATH . 'wp-settings.php';");
    let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    let config = read(&added)["wp-config.php"].clone().unwrap();
    assert!(!config.contains("sommer") && !config.contains("geheim") && config.contains("define('DB_PASSWORD', '');"), "{config}");
}

#[test]
fn only_settings_of_php_that_are_known_to_be_harmless_go_out() {
    for name in ["memory_limit", "mbstring.language", "session.cookie_lifetime", "session.name", "pcre.backtrack_limit"] {
        assert!(goes_to_a_browser(name), "{name}");
    }
    for name in ["mysqli.default_pw", "pdo_mysql.default_socket", "session.save_path", "session.save_handler", "opcache.preload", "auto_prepend_file", "error_log", "open_basedir", "smtp_password", "my.api_key", "session.", "precisio"] {
        assert!(!goes_to_a_browser(name), "{name}");
    }
    let dir = TempDir::new("azproxy-browser-ini");
    small(dir.path());
    put(&dir.path().join("app"), "azrun.ini", "memory_limit = 64M\nmysqli.default_pw = sommer\nshop.key = \"k\"\n");
    let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    let site = read(&added)[".azl/site.json"].clone().unwrap();
    assert!(site.contains("64M") && !site.contains("sommer") && !site.contains("shop.key"), "{site}");
    says(&added, "every visitor can read these 7 files of the code: about.php, azrun-router.php, index.php, lib/classes/Cart.php, lib/start.php, pages/home.php, views/page.twig, and 2 scripts of libraries");
}

/// N85: a password in the code, in each form in which people write one. The scan alone finds three of them.
#[test]
fn a_script_with_a_password_in_any_usual_form_goes_to_no_browser() {
    const PLANTED: &str = "Kq7$vR2(x|Lm9 Tz4w";
    let forms = [
        "$config['db_password'] = '@';",
        "$db['default']['password'] = '@';",
        "$dbpass = '@';",
        "$CFG->dbpass = '@';",
        "$dbpw = \"a\" . '@';\n$dbpw = '@';",
        "$passwort = '@';",
        "$password = '@';",
        "$db = new \\PDO('mysql:host=db;dbname=shop', 'shop', '@');",
        "$db = new mysqli(\n    'db',\n    'shop',\n    '@'\n);",
        "$db = new Database('db', 'shop', '@');",
        "$db = mysqli_connect($host, $user, '@');",
        "$shop->connect('db', '@');",
        "const DB_PASS = '@';",
        "define('SMTP_PASSWORD', '@');",
        "return ['mail' => ['password' => '@']];",
        "$pass = getenv('DB_PASS') ?: '@';",
        "$pass = $_SERVER['DB_PASS'] ?? '@';",
        "$pass = env('DB_PASS', '@');",
        "$app['app_key'] = '@';",
        "$signingKey = '@';",
        "$licence_key = '@';",
        "login(user: 'shop', password: '@');",
        "function password() { return '@'; }",
        "$mail->setPassword('@');",
        "Stripe::setApiKey('@');",
        "R::connect('mysql:host=db', 'shop', '@');",
        "$passwords = ['@', 'x'];",
        "$dbpass = <<<'END'\n@\nEND;",
        "// $dbpass = '@';",
        "/*\n * old: $config['password'] = '@';\n */",
        "if ($_POST['pw'] === '@') { login(); }",
    ];
    for form in forms {
        let dir = TempDir::new("azproxy-browser-form");
        small(dir.path());
        fs::remove_file(dir.path().join("app/config/db.php")).unwrap();
        put(&dir.path().join("app"), "lib/start.php", &format!("<?php\n{}\necho 1;\n", form.replace('@', PLANTED)));
        let added = add(dir.path(), &site_file(ROUTES), &[]).unwrap_or_else(|error| panic!("{form}: {error}"));
        let archive = read(&added);
        assert!(!archive.contains_key("lib/start.php") && archive.contains_key("index.php"), "{form}");
        assert!(added.files.iter().all(|file| !azlin_sdt::browser_check::holds(&file.bytes, PLANTED.as_bytes())), "{form}");
        assert!(added.warnings.iter().any(|warning| warning.starts_with("lib/start.php:")) && !added.warnings.concat().contains("Kq7"), "{form}: {:#?}", added.warnings);
        let named = ["lib/start.php".to_string()];
        assert!(add(dir.path(), &site_file(ROUTES), &named).is_ok_and(|added| read(&added).contains_key("lib/start.php")), "{form}: the person knows better");
    }
    for form in [
        "$pass = getenv('DB_PASS');",
        "$password = $_POST['password'] ?? '';",
        "if (isset($_POST['password'], $_POST['token'])) { check(); }",
        "$token = bin2hex(random_bytes(8));",
        "echo 'Passwort vergessen?';",
        "$labels = ['password' => 'password'];",
        "// the password comes from the server\n$title = 'Shop';",
        "$db = Shop::open($host, $user, $pass);",
    ] {
        assert_eq!(doubts("lib/start.php", format!("<?php {form}").as_bytes()), [], "{form}");
    }
    assert_eq!(doubts("lib/settings.php", b"<?php"), [(1, "is a file of settings by its name")]);
    assert_eq!(doubts("a.php", b"<?php\n// one\n\n// $pw = 'geheim1';\n$a = 1;\n// $pw = 'geheim2';")[..], [(4, "has a value beside a name like that of a password or a key"), (6, "has a value beside a name like that of a password or a key")]);
}

#[test]
fn nothing_is_packaged_before_the_person_has_seen_what_every_visitor_can_read() {
    let dir = TempDir::new("azproxy-browser-agree");
    small(dir.path());
    let site = site_file(ROUTES);
    let ask = |statements: &[String], agreed: Option<&str>| package(dir.path(), &site, &[], statements, agreed, false);
    let refused = ask(&[], None).unwrap_err();
    for part in ["every visitor can read these 8 files of the code: about.php, azrun-router.php, azrun-start.php, index.php,", "Nothing was packaged", "--public-code "] {
        assert!(refused.detail.contains(part), "{part} is not in {refused}");
    }
    let code = code_in(&refused);
    assert_eq!(code_in(&ask(&[], Some("yes")).unwrap_err()), code);
    says(&ask(&[], Some(&code)).unwrap(), "every visitor can read these 8 files");
    // The content of a script may change, another script and another statement ask again.
    put(&dir.path().join("app"), "about.php", "<?php echo 'more';");
    assert!(ask(&[], Some(&code)).is_ok());
    let statements = ["posts (read): ID, title".to_string()];
    let more = ask(&statements, Some(&code)).unwrap_err();
    assert!(more.detail.contains("What the approved statements give, every visitor can read too: posts (read): ID, title") && code_in(&more) != code, "{more}");
    put(&dir.path().join("app"), "new.php", "<?php echo 1;");
    assert_ne!(code_in(&ask(&[], Some(&code)).unwrap_err()), code);
}

#[test]
fn a_site_whose_served_folder_is_not_told_stays_on_the_server() {
    let dir = TempDir::new("azproxy-browser-served");
    small(dir.path());
    let app = dir.path().join("app");
    put(&app, "public/index.php", "<?php echo 'front';");
    put(&app, "private.php", "<?php echo 'nobody reaches this';");
    let site = |served: &str| site_file(ROUTES).replace("\"-t\", \"/app\"", served);
    for (served, docroot) in [("\"-t\", \"/app/public\"", "/app/public"), ("\"-t\", \"public\"", "/app/public"), ("\"-t\", \"./public/\"", "/app/public"), ("\"-t\", \".\"", "/app")] {
        let archive = read(&add(dir.path(), &site(served), &[]).unwrap());
        let json: Value = serde_json::from_str(archive[".azl/site.json"].as_deref().unwrap()).unwrap();
        assert_eq!((json["docroot"].as_str(), archive.contains_key("private.php")), (Some(docroot), docroot == "/app"), "{served}");
    }
    for served in ["\"-n\", \"/app\"", "\"-t\", \"/srv\"", "\"-t\", \"/application\"", "\"-t\", \"../srv\""] {
        let added = add(dir.path(), &site(served), &[]).unwrap();
        assert!(added.files.is_empty(), "{served}");
        says(&added, "the PHP of this site runs on the server: run.command does not name the folder that it serves");
    }
}

#[test]
fn a_script_that_is_too_large_to_be_looked_at_stays() {
    let dir = TempDir::new("azproxy-browser-large");
    small(dir.path());
    put(&dir.path().join("app"), "lib/start.php", &format!("<?php\n/*{}*/", "x".repeat(usize::try_from(MOST_FILE).unwrap())));
    assert!(!read(&add(dir.path(), &site_file(ROUTES), &[]).unwrap()).contains_key("lib/start.php"));
}

#[test]
fn a_wordpress_without_a_database_that_a_browser_reaches_stays_on_the_server() {
    let dir = TempDir::new("azproxy-browser-wp-server");
    wordpress(dir.path());
    let without = add(dir.path(), &site_file(&ROUTES.replace(", \"relay\": {}", "")), &[]).unwrap();
    assert!(without.files.is_empty());
    says(&without, "the PHP of this site runs on the server: a browser reaches the database over the relay, and azproxy.json has none");
    put(&dir.path().join("app"), "wp-content/db.php", "<?php // a database in a file");
    let file = add(dir.path(), &site_file(ROUTES), &[]).unwrap();
    assert!(file.files.is_empty() && file.prepend.is_none());
    says(&file, "wp-content/db.php reaches a database that is a file on the server");
}

#[test]
fn the_names_follow_the_bytes_and_the_runtime_is_apart_from_the_site() {
    let dir = TempDir::new("azproxy-browser-names");
    wordpress(dir.path());
    let names = |added: &Added| {
        let find = |part: &str| added.files.iter().find(|file| file.path.starts_with(part)).unwrap().path.clone();
        (find("/_azl/rt/"), added.files.iter().find(|file| file.path.ends_with(".pak")).unwrap().path.clone())
    };
    let first = names(&add(dir.path(), &site_file(ROUTES), &[]).unwrap());
    assert_eq!(names(&add(dir.path(), &site_file(ROUTES), &[]).unwrap()), first, "the same files give the same names");
    // A script that the archive only names has the same size and other bytes.
    put(&dir.path().join("app"), "wp-includes/rare.php", "<?PHP");
    let second = names(&add(dir.path(), &site_file(ROUTES), &[]).unwrap());
    assert_eq!(second.0, first.0, "the runtime is not loaded again for a change of the site");
    assert_ne!(second.1, first.1);
}

#[test]
fn an_archive_is_sorted_by_folder_and_then_by_name() {
    let mut items = BTreeMap::new();
    for path in ["b/z.php", "a.php", "b.php", "b-c/x.php", "b/c/d.php"] {
        items.insert(path.to_string(), Item::Here(path.as_bytes().to_vec()));
    }
    items.insert("b/named.css".to_string(), Item::Named(7));
    let bytes = archive(&items);
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text, "AZLPAK1 90\n1767225600\n5 0 a.php\n5 5 b.php\n9 10 b-c/x.php\n7 - b/named.css\n7 19 b/z.php\n9 26 b/c/d.php\na.phpb.phpb-c/x.phpb/z.phpb/c/d.php");
}

#[test]
fn a_runtime_that_is_not_the_one_of_its_list_is_refused() {
    let dir = TempDir::new("azproxy-browser-kit");
    kit(dir.path());
    put(dir.path(), "php.js", "another");
    let failure = Kit::read(dir.path()).unwrap_err();
    assert!(failure.message.contains("php.js is not the file that SHA256SUMS names"), "{}", failure.message);
    fs::remove_file(dir.path().join("php.wasm")).unwrap();
    assert_eq!(Kit::read(dir.path()).unwrap_err().exit, exit::IO);
}

#[test]
fn the_package_has_the_files_and_the_server_puts_the_page_script_into_its_pages() {
    let dir = TempDir::new("azproxy-browser-pack");
    small(dir.path());
    fs::remove_file(dir.path().join("app/config/db.php")).unwrap();
    put(dir.path(), sitefile::FILE, &site_file(ROUTES));
    let source = Here(Parts { kit: kit(&dir.path().join("kit")), statements: Vec::new() });
    let code = code_in(&package(dir.path(), &site_file(ROUTES), &[], &[], None, false).unwrap_err());
    let browser = BrowserPhp { source: &source, public: &[], settings_table_ok: false, agreed: Some(&code) };
    let out = dir.path().join("x.sdt");
    let request = pack::Request { folder: dir.path(), out: &out, version: None, allow: &[], now: 1_800_000_000, until: None, generator: "azproxy 0.3.0", program_version: PROGRAM, browser: Some(&browser) };
    let owner = OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let made = pack::pack(&request, &mut FixedLedger { site_id: [7; 16], highest: None }, &owner, &SdtLimits::default(), &mut OsRng).unwrap_or_else(|error| panic!("{error}"));
    let source = FileSource::open(&out).unwrap();
    let options = azlin_sdt::sdtfile::OpenOptions { limits: SdtLimits::default(), program_version: PROGRAM.to_string(), publisher: Some(made.publisher) };
    let opened = azlin_sdt::sdtfile::open(&source, &options).unwrap();
    let command = &opened.meta.run.as_ref().unwrap().command;
    assert_eq!(command[..4], ["php", "-d", "auto_prepend_file=/app/_azl/prepend.php", "-c"]);
    let entry = opened.index.find("files/_azl/prepend.php").unwrap();
    let prepend = String::from_utf8(opened.read_verified(&source, entry).unwrap()).unwrap();
    assert!(prepend.contains(START_TAG) && prepend.ends_with("require '/app/azrun-start.php';\n"), "{prepend}");
    let names: Vec<&str> = opened.index.entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names.iter().filter(|name| name.starts_with("files/_azl/rt/")).count(), 4);
    assert!(names.iter().any(|name| name.starts_with("variants/br/_azl/app/") && name.ends_with(".pak")), "{names:?}");
}

/// The runtime of [`kit`] in one file, as `pack.mjs` writes it.
fn packed(parts: &[(&str, &str)]) -> Vec<u8> {
    let list: String = parts.iter().map(|(name, text)| format!("file {name} {}\n", text.len())).collect();
    let bytes: String = parts.iter().map(|(_, text)| *text).collect();
    format!("azlin-php-browser 1\n{list}\n{bytes}").into_bytes()
}

#[test]
fn the_one_file_of_a_release_is_the_runtime_or_nothing() {
    let parts = [("LICENSES.txt", "words"), ("php.js", "js\n\nmore"), ("php.wasm", "wasm"), ("php.wasm.br", "br")];
    let good = packed(&parts);
    let kit = Kit::unpack(&good).unwrap();
    let files: BTreeMap<&str, &[u8]> = kit.files.iter().map(|(name, bytes)| (*name, bytes.as_slice())).collect();
    assert_eq!(files, BTreeMap::from([("LICENSES.txt", &b"words"[..]), ("php.js", b"js\n\nmore"), ("php.wasm", b"wasm")]));
    assert_eq!(kit.wasm_br.as_deref(), Some(&b"br"[..]));
    let more = [good.clone(), b"x".to_vec()].concat();
    let twice = packed(&[parts[0], parts[1], parts[2], parts[2]]);
    let later = String::from_utf8(good.clone()).unwrap().replace("browser 1", "browser 2").into_bytes();
    let huge = b"azlin-php-browser 1\nfile php.wasm 18446744073709551615\n\n".to_vec();
    for (bytes, why) in [(&good[..good.len() - 1], "not whole"), (&more, "more in it"), (&twice, "twice"), (&packed(&parts[..2]), "php.wasm is missing"), (&later, "another version"), (&huge, "not whole"), (b"", "no end"), (&[b'a'; 4096], "no end")] {
        let failure = Kit::unpack(bytes).unwrap_err();
        assert!(failure.message.contains(why), "{why}: {}", failure.message);
    }
}

#[test]
fn a_file_of_a_release_that_is_larger_than_the_runtime_can_be_is_refused() {
    let refused = Kit::unpack(&vec![b'a'; usize::try_from(KIT_MAX_BYTES).unwrap() + 1]).unwrap_err();
    assert!(refused.message.contains("larger than the runtime can be"), "{}", refused.message);
}
