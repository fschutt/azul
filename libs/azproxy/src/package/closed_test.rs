use azlin_sdt::sitefile;
use azul_storage::testing::TempDir;

use super::*;

const STATIC: &str = r#""site": { "name": "P", "hosts": ["p.test"], "kind": "static" }, "package": { "root": "dist"MORE_OF_THE_PACKAGE }"#;
const APP: &str = r#""site": { "name": "P", "hosts": ["p.test"], "kind": "php" }, "package": { "root": "app" },
  "run": { "runtime": { "tool": "php", "version": "8.3.2102", "sha256": "sha256-57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0" },
    "command": ["php", "-S", "127.0.0.1:${PORT}", "-t", "/app/public"], "workdir": "/app", "mounts": [{ "guest": "/app", "from": "tree" }] }"#;

const PASSWORD: &str = "AuthType Basic\nAuthUserFile /home/shop/.htpasswd\nRequire valid-user\n";
const SHUT: &str = "Order deny,allow\nDeny from all\n";
/// The usual file of a front controller, which guards nothing.
const FRONT: &str = "<IfModule mod_rewrite.c>\nRewriteEngine On\nRewriteBase /\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteRule . /index.php [L]\n</IfModule>\nErrorDocument 404 /404.html\n";
/// The one that a plugin of the release of WordPress brings: scripts closed, pictures open.
const PLUGIN: &str = "<IfModule !mod_authz_core.c>\nOrder Deny,Allow\nDeny from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all denied\n</IfModule>\n<FilesMatch \"^(form\\.js|logo\\.png)$\">\n<IfModule !mod_authz_core.c>\nAllow from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all granted\n</IfModule>\n</FilesMatch>\n";

/// What the packager says of a folder with these files; `site` is the text of its `azproxy.json` without the format and the routes.
fn of(site: &str, routes: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let dir = TempDir::new("azproxy-closed");
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let text = format!("{{ \"format\": 3, {site}{routes} }}");
    let meta = sitefile::parse(&text, env!("CARGO_PKG_VERSION")).unwrap_or_else(|error| panic!("{error}\n{text}")).meta;
    look(dir.path(), &meta, &Limits::default()).map_err(|failure| format!("{} {}", failure.code, failure.message))
}

fn pages(more: &str) -> String {
    STATIC.replace("MORE_OF_THE_PACKAGE", more)
}

#[test]
fn finished_pages_with_a_guard_make_no_package() {
    for (dir, text, said) in [
        ("members/", PASSWORD, "pkg-closed members/.htaccess:1: AuthType"),
        ("", PASSWORD, "pkg-closed .htaccess:1: AuthType"),
        ("a/b/", "Require user anna\n", "pkg-closed a/b/.htaccess:1: Require"),
        ("intern/", SHUT, "pkg-closed intern/.htaccess closes this folder"),
        ("intern/", "Require all denied\n", "pkg-closed intern/.htaccess closes this folder"),
        ("intern/", PLUGIN, "pkg-closed intern/.htaccess closes this folder"),
    ] {
        let path = format!("dist/{dir}.htaccess");
        let refused = of(&pages(""), "", &[("dist/index.html", "x"), (&path, text)]).unwrap_err();
        assert!(refused.starts_with(said) && refused.contains(&format!("\"/{dir}*\" in \"deny\"")), "{refused}");
    }
}

#[test]
fn a_folder_that_the_site_file_closes_too_goes_through() {
    let files = [("dist/index.html", "x"), ("dist/members/a.html", "x"), ("dist/members/.htaccess", PASSWORD), ("dist/members/old/.htaccess", SHUT)];
    for routes in [r#", "routes": { "deny": ["/members/*"] }"#, r#", "routes": { "deny": ["/*"] }"#] {
        assert_eq!(of(&pages(""), routes, &files), Ok(()), "{routes}");
    }
    assert_eq!(of(&pages(r#", "exclude": ["/members/*"]"#), "", &files), Ok(()), "it is not in the package");
    // A rule for one page of the folder, or for another folder, closes nothing of the rest.
    for routes in [r#", "routes": { "deny": ["/members/a.html"] }"#, r#", "routes": { "deny": ["/members/old/*"] }"#, r#", "routes": { "deny": ["/member/*"] }"#] {
        assert!(of(&pages(""), routes, &files).is_err_and(|refused| refused.starts_with("pkg-closed members/.htaccess:1")), "{routes}");
    }
}

#[test]
fn usual_sites_go_through() {
    let usual = "Options -Indexes\n<FilesMatch \"\\.(css|js)$\">\nHeader set Cache-Control \"max-age=86400\"\n</FilesMatch>\n<Files .env>\nRequire all denied\n</Files>\n";
    assert_eq!(of(&pages(""), "", &[("dist/index.html", "x")]), Ok(()));
    assert_eq!(of(&pages(""), "", &[("dist/index.html", "x"), ("dist/.htaccess", FRONT), ("dist/css/.htaccess", usual), ("notes/.htaccess", PASSWORD)]), Ok(()), "what is no part of the site is not looked at");
    // An app closes its own folders, for its own server.
    let app = [("app/public/index.php", "<?php"), ("app/public/.htaccess", FRONT), ("app/public/plugins/a/.htaccess", PLUGIN), ("app/vendor/.htaccess", SHUT)];
    assert_eq!(of(APP, "", &app), Ok(()));
    let with = |text| app.iter().copied().chain([("app/public/admin/.htaccess", text)]).collect::<Vec<_>>();
    assert!(of(APP, "", &with(PASSWORD)).is_err_and(|refused| refused.starts_with("pkg-closed public/admin/.htaccess:1: AuthType")));
    for routes in [r#", "routes": { "deny": ["/admin/*"] }"#, r#", "routes": { "preview_only": ["/admin/*"] }"#] {
        assert_eq!(of(APP, routes, &with(PASSWORD)), Ok(()), "the address does not have the served folder in it");
    }
}

#[test]
fn a_build_of_the_packager_and_a_file_that_nobody_wrote() {
    let guarded = ("dist/members/.htaccess", PASSWORD);
    assert_eq!(of(&pages(""), "", &[("dist/index.html", "x"), guarded, (BUILD_MARKER, "")]), Ok(()), "its rules are the ones of these files");
    let large = "#".repeat(usize::try_from(MOST_BYTES).unwrap() + 1);
    assert!(of(&pages(""), "", &[("dist/index.html", "x"), ("dist/.htaccess", &large)]).is_err_and(|refused| refused.starts_with("pkg-closed .htaccess cannot be read or is too large")));
}
