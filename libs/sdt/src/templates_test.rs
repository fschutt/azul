use super::*;
use crate::{
    path::check_path,
    proxy::valid_host,
    sitefile::{self, FILE},
    sitemeta::Kind,
};

fn author(text: &str) -> crate::error::Result<crate::sitemeta::SiteMeta> {
    sitefile::parse(text, crate::pack::AZPROXY_VERSION).map(|site| site.meta)
}

#[test]
fn every_template_has_one_name() {
    assert_eq!(names(), ["static", "spa", "astro", "svelte", "next", "remix", "gatsby", "angular", "docusaurus", "eleventy", "hexo", "hugo", "jekyll", "mkdocs", "pelican", "sphinx", "vitepress", "zola", "az-app", "php", "wordpress", "laravel"]);
    assert!(find("static").is_some() && find("hono").is_none() && find("django").is_none() && find("").is_none());
}

#[test]
fn every_site_file_of_a_template_is_read_by_the_reader_of_the_packager() {
    for template in &TEMPLATES {
        let files = render(template, "docs", None);
        let (_, text) = files.iter().find(|(path, _)| path == FILE).unwrap_or_else(|| panic!("{} has no azproxy.json", template.name));
        let meta = author(text).unwrap_or_else(|error| panic!("{}: {error}", template.name));
        assert!(text.contains(&format!("\"kind\": \"{}\"", template.kind)), "{}", template.name);
        assert_eq!(meta.site.name, "docs");
        assert_eq!(meta.site.hosts, ["docs.example.org"]);
        assert_eq!(template.needs_runner, meta.site.kind == Kind::Wasix, "{}", template.name);
        assert_eq!(template.kind == "php", meta.run.is_some() && meta.web.php.is_some(), "{}", template.name);
    }
}

#[test]
fn the_files_of_a_template_have_plain_paths_and_no_placeholder_is_left() {
    for template in &TEMPLATES {
        let mut seen = std::collections::HashSet::new();
        for (path, text) in render(template, "my-docs", None) {
            assert!(seen.insert(path.clone()), "{} writes {path} twice", template.name);
            assert!(!path.starts_with('/') && !path.ends_with('/'), "{path}");
            check_path(&format!("/{path}"), 2048).unwrap_or_else(|error| panic!("{} {path}: {error}", template.name));
            for placeholder in ["@NAME@", "@HOST@", "@DIR@"] {
                assert!(!text.contains(placeholder), "{} {path} keeps {placeholder}", template.name);
            }
            assert!(text.ends_with('\n'), "{} {path} ends without a new line", template.name);
        }
        for line in next_lines(template, "my-docs", false, false) {
            assert!(line.starts_with("Next: "), "{line}");
            assert!(!line.contains("@DIR@"), "{line}");
        }
        assert!(!template.next.is_empty(), "{}", template.name);
    }
}

#[test]
fn the_text_of_the_templates_is_ascii_and_holds_no_tab() {
    for template in &TEMPLATES {
        for file in template.files {
            assert!(file.text.is_ascii(), "{} {} is not ASCII", template.name, file.path);
            assert!(!file.text.contains('\t'), "{} {} holds a tab", template.name, file.path);
        }
        assert!(template.about.is_ascii() && !template.about.is_empty());
    }
}

#[test]
fn the_php_files_start_as_php_and_hold_no_literal_secret() {
    for template in &TEMPLATES {
        for file in template.files.iter().filter(|file| file.path.ends_with(".php")) {
            assert!(file.text.starts_with("<?php\n"), "{} {}", template.name, file.path);
        }
        for file in template.files.iter().filter(|file| file.path.ends_with("wp-config.php")) {
            assert_eq!(crate::pack_checks::wp_literal(file.text.as_bytes()), None, "{}", template.name);
        }
    }
}

#[test]
fn the_wordpress_template_names_the_two_downloads_with_their_checksums_and_carries_no_wordpress() {
    let wordpress = find("wordpress").unwrap();
    let next = next_lines(wordpress, "blog", false, false).join("\n");
    assert!(next.contains("https://downloads.wordpress.org/release/wordpress-7.2.zip"));
    assert!(next.contains("1c2cc8b25bf47aedc0bf5efcdd3188280cadab326ef40f2f90f84940517889a7"));
    assert!(next.contains("https://downloads.wordpress.org/plugin/sqlite-database-integration.3.2.1.zip"));
    assert!(next.contains("931fb6767b8296e69eb6e681725f4b194cc7faabb9b0976150553d14277bf798"));
    assert!(next.contains("blog/app/wp-content/db.php") && next.contains("azproxy deploy blog --setup blog/setup.json --generate-password"));
    let paths: Vec<&str> = wordpress.files.iter().map(|file| file.path).collect();
    assert_eq!(paths.len(), 13);
    for path in &paths {
        assert!(!path.contains("wp-includes") && !path.contains("wp-admin") && !path.ends_with("wp-load.php") && !path.contains("wp-content/plugins/"), "{path}");
    }
    let mu = wordpress.files.iter().find(|file| file.path.ends_with("mu-plugins/azrun.php")).unwrap();
    assert!(mu.text.contains("License: GPL-2.0-or-later"));
}

#[test]
fn a_template_says_which_databases_its_sites_can_use() {
    for template in &TEMPLATES {
        let php = template.files.iter().any(|file| file.path.ends_with(".php"));
        let kinds = databases(template).unwrap();
        assert_eq!(kinds.contains(&DatabaseKind::MySql), php, "{}: {kinds:?}", template.name);
    }
    assert_eq!(databases(find("wordpress").unwrap()).unwrap(), [DatabaseKind::MySql]);
}

/// The app runner knows no app. What only a WordPress needs of it is the first file that its PHP reads.
#[test]
fn the_wordpress_template_brings_the_file_that_joins_it_to_the_app_runner() {
    let wordpress = find("wordpress").unwrap();
    let text = |path: &str| wordpress.files.iter().find(|file| file.path == path).unwrap().text;
    assert!(text("app/azrun.ini").lines().any(|line| line == "auto_prepend_file = /app/azrun-wordpress.php"));
    let own = text("app/azrun-wordpress.php");
    for part in ["'DB_ENGINE' => 'mysql'", "$user .= '.e'", "phpmailer_init", "'WP_PROXY_HOST'", "'DISALLOW_FILE_MODS' => true"] {
        assert!(own.contains(part), "{part}");
    }
    let meta = author(&text(FILE).replace("@NAME@", "Blog").replace("@HOST@", "blog.example.org")).unwrap();
    assert!(meta.routes.deny.iter().any(|path| path == "/azrun-*"), "no visitor reaches the file");
}

#[test]
fn the_wordpress_template_has_no_installer_that_anybody_reaches() {
    let wordpress = find("wordpress").unwrap();
    let json = wordpress.files.iter().find(|file| file.path == FILE).unwrap().text;
    assert!(json.contains("\"first\": \"live\"") && json.contains("\"preview\": true"), "the first version is live, and closed until its setup has run");
    let meta = author(&json.replace("@NAME@", "Blog").replace("@HOST@", "blog.example.org")).unwrap();
    assert!(meta.routes.preview_only.is_empty());
    for page in ["wp-admin/install.php", "wp-admin/setup-config.php"] {
        assert!(meta.routes.deny.contains(&format!("/{page}")) && meta.package.exclude.iter().any(|path| path == page), "{page}");
    }
    let setup = meta.run.unwrap().setup.unwrap();
    assert_eq!(setup.command, crate::setups::COMMAND);
    assert_eq!((setup.values.iter().map(String::as_str).collect::<Vec<_>>(), setup.secrets), (crate::setups::WORDPRESS.values.to_vec(), vec!["password".to_string()]));
    assert!(wordpress.files.iter().any(|file| file.path == "app/azrun-setup.php"));
    // The values lie beside the app folder, so they are in no package, and the file has no password.
    let values = wordpress.files.iter().find(|file| file.path == "setup.json").unwrap().text;
    assert!(!values.contains("password"));
}

#[test]
fn the_laravel_template_sets_the_site_up_and_keeps_its_values_out_of_the_package() {
    let laravel = find("laravel").unwrap();
    let meta = author(&laravel.files[0].text.replace("@NAME@", "Shop").replace("@HOST@", "shop.example.org")).unwrap();
    let setup = meta.run.unwrap().setup.unwrap();
    assert_eq!((setup.values.iter().map(String::as_str).collect::<Vec<_>>(), setup.secrets), (crate::setups::LARAVEL.values.to_vec(), vec!["password".to_string()]));
    // The app folder is the folder of the template, so the values lie in it.
    assert!(meta.package.exclude.iter().any(|path| path == "setup.json"));
    let step = laravel.files.iter().find(|file| file.path == crate::setups::FILE).unwrap();
    assert_eq!(step.text, crate::setups::LARAVEL.text);
    assert!(!laravel.files.iter().find(|file| file.path == "setup.json").unwrap().text.contains("password"));
}

#[test]
fn the_runtime_that_three_templates_name_is_one_pinned_digest() {
    let digest = "sha256-c34e6e4a190fed982fdc202b6e7324b657e12f6a05414e01abb5f4d3cf3b878c";
    for name in ["php", "wordpress", "laravel"] {
        let text = &find(name).unwrap().files[0].text;
        assert!(text.contains(digest) && text.contains("\"version\": \"8.3.38\""), "{name}");
    }
}

#[test]
fn the_list_line_says_which_templates_need_the_app_runner() {
    assert_eq!(list_line(find("static").unwrap()), "static     static      a folder of pages that are served as they are");
    let line = list_line(find("wordpress").unwrap());
    assert!(line.starts_with("wordpress  php         a WordPress site"), "{line}");
    assert!(line.ends_with("; needs a proxy that has the app runner (azproxy install --runner)"), "{line}");
    for template in &TEMPLATES {
        assert_eq!(list_line(template).contains(NEEDS_RUNNER_TEXT), template.needs_runner, "{}", template.name);
        assert!(!list_line(template).contains('\n'));
    }
}

#[test]
fn the_title_and_the_host_come_from_the_name_of_the_folder() {
    assert_eq!(title_of("docs"), "docs");
    assert_eq!(title_of("my \"best\" \\site"), "my best site");
    assert_eq!(title_of("\"\""), "My site");
    assert_eq!(host_of("docs"), "docs.example.org");
    assert_eq!(host_of("My Docs_2!"), "my-docs-2.example.org");
    assert_eq!(host_of("!!!"), "site.example.org");
    assert!([host_of("docs").as_str(), "example.com", "a.example.com"].iter().all(|host| is_example(host)));
    assert!(!["myexample.org", "example.org.test", "docs.test", ""].iter().any(|host| is_example(host)));
    assert_eq!(host_of(&"x".repeat(100)), format!("{}.example.org", "x".repeat(40)));
    for name in ["docs", "My Docs_2!", "!!!", "\u{e9}t\u{e9}"] {
        assert!(valid_host(&host_of(name)), "{name}");
    }
}

#[test]
fn a_folder_path_gives_its_last_name_and_the_whole_path_goes_into_the_next_lines() {
    let files = render(find("static").unwrap(), "sites/blog", None);
    assert!(files[0].1.contains("\"name\": \"blog\"") && files[0].1.contains("\"hosts\": [\"blog.example.org\"]"));
    assert_eq!(next_lines(find("static").unwrap(), "sites/blog", false, false), ["Next: write the host of your site in sites/blog/azproxy.json and edit sites/blog/index.html, then: azproxy package sites/blog sites/blog.sdt"]);
}

#[test]
fn a_host_that_is_given_stands_in_the_place_of_the_example() {
    let files = render(find("wordpress").unwrap(), "blog", Some("shop.firma.de"));
    let text = |path: &str| files.iter().find(|(have, _)| have == path).map(|(_, text)| text.clone()).unwrap();
    assert!(text(FILE).contains("\"hosts\": [\"shop.firma.de\"]") && !text(FILE).contains("example.org"));
    assert!(text("setup.json").contains("admin@shop.firma.de"));
}

/// `shell.PHP` and a folder with an `index.php` in it are programs for the PHP server as `shell.php` is. Tried with PHP 8.6: 403 for all four addresses.
#[test]
fn the_router_of_the_template_runs_no_program_from_the_uploads_in_any_case_and_in_no_folder() {
    let router = find("wordpress").unwrap().files.iter().find(|file| file.path == "app/azrun-router.php").unwrap().text;
    let asked = router.find("if ($private && preg_match('#\\.php$#i', $file) === 1)").expect("the uploads are asked in any case");
    let folder = router.find("$file = realpath($file . $index);").expect("a folder is the index file in it");
    assert!(folder < asked);
}
