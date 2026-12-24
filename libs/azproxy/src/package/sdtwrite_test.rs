use azlin_sdt::{
    sitemeta::{self, Mode, Options},
    Limits as SdtLimits,
};

use super::*;
use crate::package::{
    detect::Framework,
    htaccess::Front,
    quotes::{Line, Setting, Turned},
};

fn detection(framework: Framework, docroot: &str, short_tags: usize) -> Detection {
    Detection {
        framework,
        app_root: String::new(),
        docroot: docroot.to_string(),
        php_files: Vec::new(),
        short_tags: (short_tags, Vec::new()),
        extensions: Vec::new(),
        facts: Vec::new(),
        refusals: Vec::new(),
        inner: None,
        missing_includes: Vec::new(),
    }
}

fn parses(text: &str) {
    let options = Options { mode: Mode::Author, program_version: "0.2.0".to_string() };
    if let Err(error) = sitemeta::parse(text, &options, &SdtLimits::default()) {
        panic!("{error}\n{text}");
    }
}

#[test]
fn a_raw_php_site_with_translated_rules_is_a_valid_sdt_toml() {
    let mut rules = Rules::default();
    rules.read(".htaccess", "/", "ExpiresByType text/css \"access plus 1 year\"\nHeader set X-Frame-Options \"DENY\"\nRedirect 301 /old.php /new.php\nErrorDocument 404 /404.php\n");
    rules.read("php/.htaccess", "/php/", "Require local\n");
    rules.finish();
    let found = detection(Framework::RawPhp, "", 3);
    let spec = Spec { name: "maps4print-old", host: "m4p-old.example.test", detection: &found, rules: &rules, statics: vec!["css".into(), "img".into()], health: "/index.php".into(), allow: Vec::new(), set_up: false, uses_database: true };
    let text = sdt_toml(&spec);
    parses(&text);
    assert!(text.contains("command = [\"php\", \"-c\", \"/app/azrun.ini\", \"-S\", \"127.0.0.1:${PORT}\", \"-t\", \"/app\", \"/app/azrun-router.php\"]"), "{text}");
    assert!(text.contains("\"/php/*\""));
    assert!(text.contains("\"/vendor/*\""));
    assert!(text.contains("ttl = \"365d\""));
    assert!(text.contains("prefix = \"/css/\""));
    assert_eq!(runtime_line(), "runtime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c\" }", "the pin of the template php");
}

/// The line of the file that begins with `key`.
fn line(text: &str, key: &str) -> String {
    text.lines().find(|line| line.starts_with(key)).unwrap_or_default().to_string()
}

#[test]
fn an_installer_in_a_folder_of_the_site_is_reached_by_no_visitor() {
    let spec = |found: &Detection| sdt_toml(&Spec { name: "shop", host: "shop.example.test", detection: found, rules: &Rules::default(), statics: Vec::new(), health: "/index.php".into(), allow: Vec::new(), set_up: false, uses_database: true });
    let mut found = detection(Framework::RawPhp, "", 0);
    let plain = spec(&found);
    parses(&plain);
    for key in ["exclude = ", "deny = "] {
        assert!(line(&plain, key).contains("\"*/wp-admin/install.php\"") && line(&plain, key).contains("\"*/wp-admin/setup-config.php\""), "{key}: {plain}");
    }
    assert!(!plain.contains("preview_only") && !plain.contains("[run.setup]"));
    found.inner = Some(("cms".to_string(), Framework::Drupal { version: None, old: false }));
    let inner = spec(&found);
    parses(&inner);
    assert_eq!(line(&inner, "preview_only = "), "preview_only = [\"/cms/core/install.php\"]");
}

#[test]
fn a_laravel_app_uses_the_router_of_the_build_and_its_public_folder() {
    let mut found = detection(Framework::Laravel { version: Some("5.4.36".into()) }, "public", 0);
    let spec = Spec { name: "maps4print", host: "m4p.example.test", detection: &found, rules: &Rules::default(), statics: Vec::new(), health: "/".into(), allow: vec!["/public/cacert.pem".into()], set_up: false, uses_database: true };
    let text = sdt_toml(&spec);
    parses(&text);
    assert!(text.contains("\"-t\", \"/app/public\", \"/app/public/azrun-router.php\"]"), "{text}");
    assert!(text.contains("APP_KEY = \"${secret:APP_KEY}\"") && text.contains("\nallow = [\"/public/cacert.pem\"]\n"));
    assert!(!text.contains("\"/vendor/*\""), "vendor/ is outside the public folder");
    assert!(!text.contains("[run.setup]"), "without migrations the step has nothing to make");
    found.php_files.push("database/migrations/2014_10_12_000000_create_users_table.php".to_string());
    let text = sdt_toml(&Spec { name: "maps4print", host: "m4p.example.test", detection: &found, rules: &Rules::default(), statics: Vec::new(), health: "/".into(), allow: Vec::new(), set_up: false, uses_database: true });
    parses(&text);
    assert!(text.contains("\n[run.setup]\n"), "{text}");
}

/// A framework that runs without a database is asked for one by its code; a CMS always has one.
#[test]
fn a_framework_without_a_database_names_none() {
    let text = |framework: Framework, uses_database: bool| {
        let found = detection(framework, "public", 0);
        let text = sdt_toml(&Spec { name: "x", host: "x.example.test", detection: &found, rules: &Rules::default(), statics: Vec::new(), health: "/".into(), allow: Vec::new(), set_up: false, uses_database });
        parses(&text);
        text
    };
    for (framework, uses_database, has_one) in [(Framework::Symfony, false, false), (Framework::Symfony, true, true), (Framework::WordPress, false, true)] {
        let text = text(framework, uses_database);
        assert_eq!((line(&text, "secrets = ").contains("DB_PASSWORD"), text.contains("${secret:DB_PASSWORD}")), (has_one, has_one), "{text}");
    }
}

#[test]
fn the_router_is_the_rules_of_the_site_as_data() {
    let mut rules = Rules::default();
    rules.pages.push(("/about".into(), "/about.php".into()));
    rules.fronts.push(Front { dir: "/".into(), script: "/index.php".into(), param: None });
    rules.fronts.push(Front { dir: "/blog/".into(), script: "/blog/index.php".into(), param: Some("url".into()) });
    rules.read("a/b/.htaccess", "/a/b/", "Deny from all\n");
    rules.read(".htaccess", "/", "<Files \"it's.php\">\nDeny from all\n</Files>\n");
    let router = router_php(&rules, &["/x*".into()], &["/install.php".into()], &["/index.php"], "public", &Escaping::Unneeded);
    for line in ["    'deny' => ['/x*'],", "    'preview' => ['/install.php'],", "    'scripts' => ['/index.php'],", "        '/about' => '/about.php',", "return require __DIR__ . '/../azrun-route.php';", "        ['/', '^it\\\\\\'s\\\\.php$', 'deny'],"] {
        assert!(router.contains(line), "{line} in\n{router}");
    }
    let line = Line { path: "it's/.htaccess".into(), line: 3, setting: Setting::Gpc, turned: Turned::On };
    let with = router_php(&rules, &[], &[], &[], "", &Escaping::Needed(line));
    assert!(router.contains("\n    'escapes' => false,\n") && with.contains("\n    'escapes' => 'it\\'s/.htaccess:3 magic_quotes_gpc on',\n"), "{with}");
    assert!(router.find("['/blog/', '/blog/index.php', 'url'],").unwrap() < router.find("['/', '/index.php', null],").unwrap(), "the longer folder is asked first");
    assert!(router.find("['/', '^it").unwrap() < router.find("['/a/b/', null, 'deny']").unwrap(), "the folders from the top down, as Apache reads them");
}

#[test]
fn the_settings_file_turns_short_tags_on_and_takes_safe_htaccess_lines() {
    let mut rules = Rules::default();
    rules.ini.push(("upload_max_filesize".into(), "20M".into()));
    rules.ini.push(("memory_limit".into(), "512M".into()));
    rules.ini.push(("auto_prepend_file".into(), "/x y.php".into()));
    let text = ini_text(&detection(Framework::RawPhp, "", 2), &rules);
    assert!(text.contains("\nshort_open_tag = On\n"));
    assert!(text.contains("\nupload_max_filesize = 20M\n"));
    assert!(text.contains("\nmemory_limit = 512M\n") && !text.contains("256M"));
    assert!(text.contains("; not taken from .htaccess: auto_prepend_file"));
    rules.ini.push(("auto_append_file".into(), String::new()));
    assert!(!ini_text(&detection(Framework::RawPhp, "", 0), &rules).contains("auto_append_file"), "switched off, as it is without a line");
    assert!(!ini_text(&detection(Framework::RawPhp, "", 0), &Rules::default()).contains("short_open_tag"));
}

#[test]
fn the_prepend_file_puts_the_check_into_html_only_and_runs_the_old_prepend_after() {
    let tag = "<script src=\"/azl-check.0a1b2c3d.js\" integrity=\"sha256-x\" defer></script>";
    let text = prepend_php(tag, "azl-check.", Some("/srv/www/it's.php"));
    assert!(text.starts_with("<?php\n"));
    assert!(text.contains("ob_start(static function (string $azHtml): string {"));
    assert!(text.contains("stripos($azHeader, 'text/html') === false"), "a response of another type stays as it is");
    assert!(text.contains(&format!("'{tag}'")) && text.contains("stripos($azHtml, 'azl-check.') !== false"));
    assert!(text.ends_with("});\nrequire '/srv/www/it\\'s.php';\n"), "{text}");
    assert!(!prepend_php(tag, "azl-check.", None).contains("require"));
    assert_eq!(text.matches('{').count(), text.matches('}').count());
}

#[test]
fn a_file_with_a_relay_asks_for_the_first_azproxy_that_reads_it() {
    let old = "format = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = \"a\"\n";
    assert_eq!(for_relay(old), old.replace("0.2.0", RELAY_SINCE));
    let newer = old.replace("0.2.0", "0.10.0");
    assert_eq!(for_relay(&newer), newer, "0.10 is above 0.3");
    for written in ["min_azproxy=\"0.2.0\"", "min_azproxy = '0.2.0'", "  min_azproxy  =  \"0.2.0\"  # the first one"] {
        let text = for_relay(&format!("format = 2\n{written}\n[site]\nname = \"a\"\n"));
        assert_eq!(text, format!("format = 2\nmin_azproxy = \"{RELAY_SINCE}\"\n[site]\nname = \"a\"\n"), "{written}");
    }
    assert!(for_relay("format = 2\n[site]\n").starts_with(&format!("min_azproxy = \"{RELAY_SINCE}\"\nformat = 2\n")));
}
