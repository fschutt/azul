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
        let files = render(template, "docs");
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
        for (path, text) in render(template, "my-docs") {
            assert!(seen.insert(path.clone()), "{} writes {path} twice", template.name);
            assert!(!path.starts_with('/') && !path.ends_with('/'), "{path}");
            check_path(&format!("/{path}"), 2048).unwrap_or_else(|error| panic!("{} {path}: {error}", template.name));
            for placeholder in ["@NAME@", "@HOST@", "@DIR@"] {
                assert!(!text.contains(placeholder), "{} {path} keeps {placeholder}", template.name);
            }
            assert!(text.ends_with('\n'), "{} {path} ends without a new line", template.name);
        }
        for line in next_lines(template, "my-docs") {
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
    let next = next_lines(wordpress, "blog").join("\n");
    assert!(next.contains("https://downloads.wordpress.org/release/wordpress-7.2.zip"));
    assert!(next.contains("1c2cc8b25bf47aedc0bf5efcdd3188280cadab326ef40f2f90f84940517889a7"));
    assert!(next.contains("https://downloads.wordpress.org/plugin/sqlite-database-integration.3.2.1.zip"));
    assert!(next.contains("931fb6767b8296e69eb6e681725f4b194cc7faabb9b0976150553d14277bf798"));
    assert!(next.contains("blog/app/wp-content/db.php") && next.contains("azproxy package blog blog.sdt"));
    let paths: Vec<&str> = wordpress.files.iter().map(|file| file.path).collect();
    assert_eq!(paths.len(), 10);
    for path in &paths {
        assert!(!path.contains("wp-includes") && !path.contains("wp-admin") && !path.ends_with("wp-load.php") && !path.contains("wp-content/plugins/"), "{path}");
    }
    let mu = wordpress.files.iter().find(|file| file.path.ends_with("mu-plugins/azrun.php")).unwrap();
    assert!(mu.text.contains("License: GPL-2.0-or-later"));
}

#[test]
fn the_wordpress_template_opens_its_installer_to_the_preview_link_only() {
    let wordpress = find("wordpress").unwrap();
    let json = wordpress.files.iter().find(|file| file.path == FILE).unwrap().text;
    assert!(json.contains("\"preview_only\": [\"/wp-admin/install.php\"]"), "the installer page of WordPress answers a preview link only");
    assert!(!json.contains("wp-install") && wordpress.files.iter().all(|file| file.path != "app/azrun-install.php"), "WordPress installs on its own page");
    assert!(json.contains("\"first\": \"staged\"") && json.contains("\"preview\": true"), "the first version is reached through the preview link");
    let meta = author(&json.replace("@NAME@", "Blog").replace("@HOST@", "blog.example.org")).unwrap();
    assert_eq!(meta.routes.preview_only, vec!["/wp-admin/install.php".to_string()]);
    assert!(!meta.routes.deny.iter().any(|pattern| pattern == "/wp-admin/install.php"));
}

#[test]
fn the_runtime_that_three_templates_name_is_one_pinned_digest() {
    let digest = "sha256-57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0";
    for name in ["php", "wordpress", "laravel"] {
        let text = &find(name).unwrap().files[0].text;
        assert!(text.contains(digest) && text.contains("\"version\": \"8.3.2102\""), "{name}");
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
    assert_eq!(host_of(&"x".repeat(100)), format!("{}.example.org", "x".repeat(40)));
    for name in ["docs", "My Docs_2!", "!!!", "\u{e9}t\u{e9}"] {
        assert!(valid_host(&host_of(name)), "{name}");
    }
}

#[test]
fn a_folder_path_gives_its_last_name_and_the_whole_path_goes_into_the_next_lines() {
    let files = render(find("static").unwrap(), "sites/blog");
    assert!(files[0].1.contains("\"name\": \"blog\"") && files[0].1.contains("\"hosts\": [\"blog.example.org\"]"));
    assert_eq!(next_lines(find("static").unwrap(), "sites/blog"), ["Next: write the host of your site in sites/blog/azproxy.json and edit sites/blog/index.html, then: azproxy package sites/blog sites/blog.sdt"]);
}
