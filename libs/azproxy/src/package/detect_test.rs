use super::*;
use crate::package::walk::{tests::fixture, walk, WalkLimits};

fn detected(files: &[(&str, &str)], overlay: &[&str]) -> Detection {
    let dir = fixture("pkg-detect", files);
    let tree = walk(dir.path(), WalkLimits::default()).unwrap();
    let overlay: Vec<String> = overlay.iter().map(|path| (*path).to_string()).collect();
    detect(&tree, &overlay)
}

const LOCK: &str = r#"{"packages": [
  {"name": "laravel/framework", "version": "v5.4.36", "require": {"php": ">=5.6.4"}},
  {"name": "doctrine/inflector", "version": "v1.1.0", "require": {"php": "^5.6 || ^7.0"}},
  {"name": "ramsey/uuid", "version": "3.7.1", "require": {"php": "^5.4 || ^7.0"}}
]}"#;

#[test]
fn a_laravel_app_in_a_subfolder_with_its_version_and_the_platform_refusal() {
    let found = detected(
        &[
            ("README.md", "x"),
            ("website/artisan", "#!/usr/bin/env php"),
            ("website/composer.json", r#"{"require": {"php": ">=5.6.4", "laravel/framework": "5.4.*"}}"#),
            ("website/composer.lock", LOCK),
            ("website/server.php", "<?php"),
            ("website/public/index.php", "<?php require __DIR__.'/../bootstrap/autoload.php';"),
            ("website/bootstrap/autoload.php", "<?php"),
            ("website/vendor/autoload.php", "<?php mysql_query('x');"),
        ],
        &[],
    );
    assert_eq!(found.framework, Framework::Laravel { version: Some("5.4.36".into()) });
    assert_eq!((found.app_root.as_str(), found.docroot.as_str()), ("website", "public"));
    let codes: Vec<&str> = found.refusals.iter().map(|refusal| refusal.code).collect();
    assert_eq!(codes, ["pkg-composer-platform"]);
    assert!(found.refusals[0].text.starts_with("2 of the locked packages"), "{}", found.refusals[0].text);
    assert!(found.facts.iter().all(|fact| fact.code != "php-removed"), "vendor/ is not the app's code");
    assert_eq!(found.php_files, ["bootstrap/autoload.php", "public/index.php", "server.php"]);
}

#[test]
fn raw_php_with_short_tags_old_functions_and_a_missing_include() {
    let files = [
        ("index.php", "<? include 'header.php'; ?>\n<?php $a = utf8_decode($b); mail($to, $s, $m); $r = ereg('x', $y);\n"),
        ("header.php", "<html>"),
        ("account.php", "<?php\nrequire_once 'php/crm/core/init.php';\n$p = new PDO('mysql:host=x');\n"),
        ("admin.php", "<?php\nrequire_once 'php/crm/core/init.php';\n"),
        ("php/crm/login.php", "<?php\nrequire_once 'core/init.php';\n$i = imagecreatefromjpeg($f); $c = curl_init();\n"),
        ("css/site.css", "a{}"),
    ];
    let found = detected(&files, &[]);
    assert_eq!(found.framework, Framework::RawPhp);
    assert_eq!(found.app_root, "");
    assert_eq!(found.short_tags, (1, vec!["index.php:1".to_string()]));
    assert_eq!(found.missing_includes, [("php/crm/core/init.php".to_string(), vec!["account.php:2".to_string(), "admin.php:2".to_string(), "php/crm/login.php:2".to_string()])]);
    let missing = found.refusals.iter().find(|refusal| refusal.code == "pkg-missing-include").unwrap();
    assert!(missing.fix.contains("--overlay DIR (DIR/php/crm/core/init.php)"));
    let codes: Vec<&str> = found.facts.iter().map(|fact| fact.code).collect();
    assert!(codes.contains(&"php-short-tags") && codes.contains(&"php-removed") && codes.contains(&"php-deprecated") && codes.contains(&"php-server-need"), "{codes:?}");
    assert_eq!(found.extensions, ["pdo", "gd", "curl"]);
    assert!(found.facts.iter().any(|fact| fact.text == "uses curl"), "the PHP of the app runner has it");
    let overlaid = detected(&files, &["php/crm/core/init.php"]);
    assert!(overlaid.missing_includes.is_empty(), "the overlay gives the file");
}

#[test]
fn an_archive_of_php_beside_the_site_is_no_source_of_it() {
    let found = detected(&[("index.php", "<?php\nrequire 'lib.php';\n"), ("lib.php", "<?php\n"), ("composer.phar", "#!/usr/bin/env php\n<?php\nrequire 'phar://composer.phar/bin/composer';\nrequire 'ClassLoader.php';\n__HALT_COMPILER(); ?>")], &[]);
    assert_eq!((found.php_files, found.missing_includes), (vec!["index.php".to_string(), "lib.php".to_string()], Vec::new()));
}

#[test]
fn the_chain_knows_wordpress_static_js_and_a_packaged_folder() {
    assert_eq!(detected(&[("azproxy.json", "x"), ("index.php", "<?php")], &[]).framework, Framework::Packaged);
    assert_eq!(detected(&[("sdt.toml", "x"), ("index.php", "<?php")], &[]).framework, Framework::Packaged);
    let wordpress = detected(&[("wp/wp-config-sample.php", "<?php"), ("wp/wp-includes/version.php", "<?php"), ("wp/index.php", "<?php")], &[]);
    assert_eq!((wordpress.framework, wordpress.app_root.as_str()), (Framework::WordPress, "wp"));
    let web = |files: &[(&str, &str)]| match detected(files, &[]).framework {
        Framework::Web(Recognised::Known(project)) => Some(project.framework),
        _ => None,
    };
    use azlin_sdt::framework::Framework as Tool;
    let astro = ("package.json", r#"{"devDependencies": {"astro": "5"}}"#);
    assert_eq!(web(&[("index.html", "<p>")]), Some(Tool::StaticHtml));
    assert_eq!(web(&[astro, ("src/pages/index.astro", "x")]), Some(Tool::Astro));
    assert_eq!(detected(&[("notes.txt", "x")], &[]).framework, Framework::Web(Recognised::None(Why::NoSign)));
    assert_eq!(web(&[astro, ("src/pages/index.astro", "x"), ("public/form.php", "<?php"), ("node_modules/a/index.js", "x"), ("node_modules/a/a.php", "<?php")]), Some(Tool::Astro), "one PHP file among its sources");
    assert_eq!(detected(&[astro, ("src/pages/index.astro", "x"), ("index.php", "<?php")], &[]).framework, Framework::RawPhp);
    assert_eq!(detected(&[("index.html", "<p>"), ("form.php", "<?php")], &[]).framework, Framework::RawPhp);
}

#[test]
fn a_cms_below_the_pages_of_a_site_is_a_part_of_it() {
    let drupal = [("cms/index.php", "<?php"), ("cms/includes/bootstrap.inc", "<?php"), ("cms/includes/database/database.inc", "<?php"), ("cms/modules/system/system.module", "<?php")];
    let mut files = vec![("index.php", "<?php"), ("cart.php", "<?php")];
    files.extend(drupal);
    let found = detected(&files, &[]);
    assert_eq!((found.framework, found.app_root.as_str()), (Framework::RawPhp, ""), "the shop is not left out");
    assert_eq!(found.inner.as_ref().map(|(dir, framework)| (dir.as_str(), framework.name())), Some(("cms", "Drupal".to_string())));
    let mut files = vec![("site/index.html", "<p>")];
    let moved: Vec<(String, &str)> = drupal.iter().map(|(path, text)| (format!("site/{path}"), *text)).collect();
    files.extend(moved.iter().map(|(path, text)| (path.as_str(), *text)));
    let found = detected(&files, &[]);
    assert_eq!((found.framework, found.app_root.as_str()), (Framework::RawPhp, "site"), "a start page in HTML is a site too");
    let blog = detected(&[("index.php", "<?php"), ("blog/wp-load.php", "<?php"), ("blog/wp-includes/version.php", "<?php")], &[]);
    assert_eq!((blog.framework, blog.inner.map(|(dir, _)| dir)), (Framework::RawPhp, Some("blog".to_string())));
    let alone = detected(&[("README.md", "x"), ("cms/index.php", "<?php"), ("cms/includes/bootstrap.inc", "<?php"), ("cms/includes/database/database.inc", "<?php"), ("cms/modules/system/system.module", "<?php")], &[]);
    assert_eq!((alone.app_root.as_str(), alone.inner), ("cms", None));
}

#[test]
fn a_start_page_in_html_is_the_top_of_a_site_of_php() {
    let found = detected(&[("index.html", "<p>"), ("kontakt.php", "<?php"), ("shop/index.php", "<?php"), ("img/a.png", "x")], &[]);
    assert_eq!((found.framework, found.app_root.as_str(), found.php_files.len()), (Framework::RawPhp, "", 2), "nothing is left out");
    let found = detected(&[(".htaccess", "DirectoryIndex start.php"), ("start.php", "<?php"), ("sub/index.php", "<?php")], &[]);
    assert_eq!(found.app_root, "", "the start page has a name of its own");
    let found = detected(&[("deploy.php", "<?php"), ("htdocs/index.php", "<?php"), ("vendor/a.php", "<?php")], &[]);
    assert_eq!(found.app_root, "htdocs");
    assert!(found.facts.iter().any(|fact| fact.code == "php-pages-outside" && fact.text.starts_with("1 pages") && fact.text.ends_with("deploy.php")), "{:?}", found.facts);
    let found = detected(&[("README.md", "x"), ("site/index.php", "<?php"), ("site/docs/index.html", "x")], &[]);
    assert_eq!(found.app_root, "site");
}

#[test]
fn composer_constraints() {
    let php = RUNNER_PHP;
    assert_eq!(constraint_allows(">=5.6.4", php), Some(true));
    assert_eq!(constraint_allows("^5.6 || ^7.0", php), Some(false));
    assert_eq!(constraint_allows("^7.1|^8.0", php), Some(true));
    assert_eq!(constraint_allows("~7.1", php), Some(false));
    assert_eq!(constraint_allows("~8.1", php), Some(true));
    assert_eq!(constraint_allows("~8.1.0", php), Some(false));
    assert_eq!(constraint_allows(">=7.2, <8.0", php), Some(false));
    assert_eq!(constraint_allows(">=7.2 <8.4", php), Some(true));
    assert_eq!(constraint_allows("8.3.*", php), Some(true));
    assert_eq!(constraint_allows("*", php), Some(true));
    assert_eq!(constraint_allows("^0.3", (0, 3, 5)), Some(true));
    assert_eq!(constraint_allows("dev-master", php), None);
}
