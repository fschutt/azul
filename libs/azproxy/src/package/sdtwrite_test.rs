use azlin_sdt::{
    sitemeta::{self, Mode, Options},
    Limits as SdtLimits,
};

use super::*;
use crate::package::{detect::Framework, htaccess::Front};

fn detection(framework: Framework, docroot: &str, router: Option<&str>, short_tags: usize) -> Detection {
    Detection {
        framework,
        app_root: String::new(),
        docroot: docroot.to_string(),
        router: router.map(str::to_string),
        php_files: Vec::new(),
        short_tags: (short_tags, Vec::new()),
        extensions: Vec::new(),
        facts: Vec::new(),
        refusals: Vec::new(),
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
    let found = detection(Framework::RawPhp, "", None, 3);
    let spec = Spec { name: "maps4print-old", host: "m4p-old.example.test", detection: &found, rules: &rules, statics: vec!["css".into(), "img".into()], health: "/index.php".into(), router: false, set_up: false };
    let text = sdt_toml(&spec);
    parses(&text);
    assert!(text.contains("command = [\"php\", \"-c\", \"/app/azrun.ini\", \"-S\", \"127.0.0.1:${PORT}\", \"-t\", \"/app\"]"), "{text}");
    assert!(text.contains("\"/php/*\""));
    assert!(text.contains("\"/vendor/*\""));
    assert!(text.contains("ttl = \"365d\""));
    assert!(text.contains("prefix = \"/css/\""));
    assert!(runtime_line().starts_with("runtime = { tool = \"php\""));
}

#[test]
fn a_laravel_app_uses_its_router_and_public_folder() {
    let found = detection(Framework::Laravel { version: Some("5.4.36".into()) }, "public", Some("server.php"), 0);
    let spec = Spec { name: "maps4print", host: "m4p.example.test", detection: &found, rules: &Rules::default(), statics: Vec::new(), health: "/".into(), router: false, set_up: false };
    let text = sdt_toml(&spec);
    parses(&text);
    assert!(text.contains("\"-t\", \"/app/public\", \"/app/server.php\"]"), "{text}");
    assert!(text.contains("APP_KEY = \"${secret:APP_KEY}\""));
    assert!(!text.contains("\"/vendor/*\""), "vendor/ is outside the public folder");
}

#[test]
fn a_router_is_written_for_fronts_and_page_maps() {
    let mut rules = Rules::default();
    assert!(router_php(&rules, &[]).is_none());
    rules.pages.push(("/about".into(), "/about.php".into()));
    rules.fronts.push(Front { dir: "/".into(), script: "/index.php".into(), param: None });
    rules.fronts.push(Front { dir: "/blog/".into(), script: "/blog/index.php".into(), param: Some("url".into()) });
    let router = router_php(&rules, &[]).unwrap();
    assert!(router.contains("    '/about' => '/about.php',"));
    let blog = router.find("['/blog/', '/blog/index.php', 'url'],").unwrap();
    let root = router.find("['/', '/index.php', null],").unwrap();
    assert!(blog < root, "the longer folder is asked first");
    let found = detection(Framework::RawPhp, "", None, 0);
    let spec = Spec { name: "x", host: "x.example.test", detection: &found, rules: &rules, statics: Vec::new(), health: "/".into(), router: true, set_up: false };
    let text = sdt_toml(&spec);
    parses(&text);
    assert!(text.contains("\"/app\", \"/app/azrun-router.php\"]"));
}

#[test]
fn the_settings_file_turns_short_tags_on_and_takes_safe_htaccess_lines() {
    let mut rules = Rules::default();
    rules.ini.push(("upload_max_filesize".into(), "20M".into()));
    rules.ini.push(("memory_limit".into(), "512M".into()));
    rules.ini.push(("auto_prepend_file".into(), "/x y.php".into()));
    let text = ini_text(&detection(Framework::RawPhp, "", None, 2), &rules);
    assert!(text.contains("\nshort_open_tag = On\n"));
    assert!(text.contains("\nupload_max_filesize = 20M\n"));
    assert!(text.contains("\nmemory_limit = 512M\n") && !text.contains("256M"));
    assert!(text.contains("; not taken from .htaccess: auto_prepend_file"));
    assert!(!ini_text(&detection(Framework::RawPhp, "", None, 0), &Rules::default()).contains("short_open_tag"));
}

#[test]
fn the_prepend_file_puts_the_check_into_html_only_and_runs_the_old_prepend_after() {
    let tag = "<script src=\"/azl-check.0a1b2c3d.js\" integrity=\"sha256-x\" defer></script>";
    let text = prepend_php(tag, Some("/srv/www/it's.php"));
    assert!(text.starts_with("<?php\n"));
    assert!(text.contains("ob_start(static function (string $azHtml): string {"));
    assert!(text.contains("stripos($azHeader, 'text/html') === false"), "a response of another type stays as it is");
    assert!(text.contains(&format!("'{tag}'")));
    assert!(text.ends_with("});\nrequire '/srv/www/it\\'s.php';\n"), "{text}");
    assert!(!prepend_php(tag, None).contains("require"));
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
