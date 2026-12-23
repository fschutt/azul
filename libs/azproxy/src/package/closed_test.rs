use azlin_sdt::sitefile;
use azul_storage::testing::TempDir;

use super::*;

const PASSWORD: &str = "AuthType Basic\nAuthUserFile /home/shop/.htpasswd\nRequire valid-user\n";
const SHUT: &str = "Order deny,allow\nDeny from all\n";
/// The usual file of a front controller, which guards nothing.
const FRONT: &str = "<IfModule mod_rewrite.c>\nRewriteEngine On\nRewriteBase /\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteRule . /index.php [L]\n</IfModule>\nErrorDocument 404 /404.html\n";
/// The one that a plugin of the release of WordPress brings: scripts closed, pictures open.
const PLUGIN: &str = "<IfModule !mod_authz_core.c>\nOrder Deny,Allow\nDeny from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all denied\n</IfModule>\n<FilesMatch \"^(form\\.js|logo\\.png)$\">\n<IfModule !mod_authz_core.c>\nAllow from all\n</IfModule>\n<IfModule mod_authz_core.c>\nRequire all granted\n</IfModule>\n</FilesMatch>\n";
const NO_PASSWORD: [&str; 5] = [
    "Options -Indexes\n<FilesMatch \"\\.(css|js)$\">\nHeader set Cache-Control \"max-age=86400\"\n</FilesMatch>\n<Files .env>\nRequire all denied\n</Files>\n",
    "AuthType None\nRequire all granted\n",
    "Require all granted\n",
    "<RequireAll>\nRequire all granted\nRequire not ip 1.2.3.4\nRequire not env bad_bot\n</RequireAll>\n",
    FRONT,
];

/// What the packager says of a folder with this `azproxy.json` and these files, each with a page beside it when it is an `.htaccess`.
fn of(site: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let dir = TempDir::new("azproxy-closed");
    let put = |path: &Path, text: &str| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    for (path, text) in files {
        let path = dir.path().join(path);
        put(&path, text);
        put(&path.with_file_name("page.html"), "x");
    }
    let meta = sitefile::parse(site, env!("CARGO_PKG_VERSION")).unwrap_or_else(|error| panic!("{error}\n{site}")).meta;
    look(dir.path(), &meta, &Limits::default()).map_err(|failure| format!("{} {}", failure.code, failure.message))
}

/// Finished pages in `dist`; `exclude` is a list of JSON.
fn pages(exclude: &str) -> String {
    format!(r#"{{ "format": 3, "site": {{ "name": "P", "hosts": ["p.test"], "kind": "static" }}, "package": {{ "root": "dist", "exclude": {exclude} }} }}"#)
}

/// An app in `app`, with this command and these routes.
fn app(command: &str, routes: &str) -> String {
    format!(
        r#"{{ "format": 3, "site": {{ "name": "P", "hosts": ["p.test"], "kind": "php" }}, "package": {{ "root": "app" }},
  "run": {{ "runtime": {{ "tool": "php", "version": "8.3.2102", "sha256": "sha256-57e4456fecc2bd3bdc6805e45127cb4e580933d5d87dbc99d65769c179b03da0" }},
    "command": [{command}], "workdir": "/app", "mounts": [{{ "guest": "/app", "from": "tree" }}] }}, "routes": {{ {routes} }} }}"#
    )
}

const PUBLIC: &str = r#""php", "-S", "127.0.0.1:${PORT}", "-t", "/app/public""#;
const TOP: &str = r#""php", "-S", "127.0.0.1:${PORT}", "-t", "/app""#;
const UNKNOWN: &str = r#""php", "/app/server.php", "${PORT}""#;

#[track_caller]
fn refused(said: Result<(), String>, start: &str, end: &str) {
    let text = said.unwrap_err();
    assert!(text.starts_with(&format!("pkg-closed {start}. azproxy does not take over this protection, so everybody could open it. ")) && text.ends_with(end), "{text}");
}

const NOT_YET: &str = "A site of finished pages cannot close a folder yet";

#[test]
fn finished_pages_with_a_guard_make_no_package() {
    for (dir, text, said) in [
        ("members/", PASSWORD, "dist/members/.htaccess:1 asks for a password for /members/"),
        ("", PASSWORD, "dist/.htaccess:1 asks for a password for the whole site"),
        ("a/b/", "Require user anna\n", "dist/a/b/.htaccess:1 asks for a password for /a/b/"),
        ("intern/", SHUT, "dist/intern/.htaccess closes /intern/"),
        ("intern/", "Require all denied\n", "dist/intern/.htaccess closes /intern/"),
        ("intern/", PLUGIN, "dist/intern/.htaccess closes /intern/"),
        ("", SHUT, "dist/.htaccess closes the whole site"),
    ] {
        refused(of(&pages("[]"), &[("dist/index.html", "x"), (&format!("dist/{dir}.htaccess"), text)]), said, NOT_YET);
    }
    // An `.htaccess` that is not packaged guarded its folder as well; a folder that is not packaged needs no guard.
    let files = [("dist/index.html", "x"), ("dist/members/.htaccess", PASSWORD)];
    refused(of(&pages(r#"[".htaccess"]"#), &files), "dist/members/.htaccess:1 asks for a password for /members/", NOT_YET);
    assert_eq!(of(&pages(r#"["/members/*"]"#), &files), Ok(()));
}

#[test]
fn a_file_beside_the_site_file_guards_the_folder_below_it() {
    refused(of(&pages("[]"), &[("dist/index.html", "x"), (".htaccess", PASSWORD)]), ".htaccess:1 asks for a password for the whole site", NOT_YET);
    refused(of(&pages("[]"), &[("dist/index.html", "x"), (".htaccess", SHUT)]), ".htaccess closes the whole site", NOT_YET);
    assert_eq!(of(&pages("[]"), &[("dist/index.html", "x"), (".htaccess", SHUT), ("dist/.htaccess", "Order allow,deny\nAllow from all\n")]), Ok(()), "the usual pair");
    refused(of(&app(PUBLIC, ""), &[("app/public/index.php", "<?php"), (".htaccess", PASSWORD)]), ".htaccess:1 asks for a password for the whole site", DOCS_URL);
}

#[test]
fn usual_sites_go_through() {
    assert_eq!(of(&pages("[]"), &[("dist/index.html", "x")]), Ok(()));
    for text in NO_PASSWORD {
        assert_eq!(of(&pages("[]"), &[("dist/index.html", "x"), (".htaccess", text), ("dist/.htaccess", text), ("dist/css/.htaccess", text), ("notes/.htaccess", PASSWORD)]), Ok(()), "{text}");
        assert_eq!(of(&app(PUBLIC, ""), &[("app/public/.htaccess", text), ("app/public/css/.htaccess", text), ("app/public/plugins/a/.htaccess", PLUGIN), ("app/vendor/.htaccess", SHUT)]), Ok(()), "{text}");
    }
}

/// The proxy compares the address of a visitor: `/public/admin/*` closes nothing of an app that is served from `public/`.
#[test]
fn a_folder_of_an_app_is_closed_where_visitors_find_it() {
    let admin = "app/public/admin/.htaccess:1 asks for a password for /admin/";
    let shop = "app/public/shop/admin/.htaccess:1 asks for a password for /shop/admin/";
    for (command, file, routes, said) in [
        (PUBLIC, "public/admin/", r#""deny": ["/admin/*"]"#, None),
        (PUBLIC, "public/admin/", r#""preview_only": ["/admin/*"]"#, None),
        (PUBLIC, "public/admin/", r#""deny": ["/*"]"#, None),
        (PUBLIC, "public/admin/", "", Some(admin)),
        (PUBLIC, "public/admin/", r#""deny": ["/public/admin/*"]"#, Some(admin)),
        (PUBLIC, "public/admin/", r#""deny": ["/admin/a.php"]"#, Some(admin)),
        (PUBLIC, "public/admin/", r#""deny": ["/admin/old/*"]"#, Some(admin)),
        (PUBLIC, "public/shop/admin/", r#""deny": ["/admin/*"]"#, Some(shop)),
        (PUBLIC, "public/shop/admin/", r#""deny": ["/shop/*"]"#, None),
        (PUBLIC, "public/", r#""deny": ["/public/*"]"#, Some("app/public/.htaccess:1 asks for a password for the whole site")),
        (PUBLIC, "public/", r#""preview_only": ["/*"]"#, None),
        (PUBLIC, "", "", Some("app/.htaccess:1 asks for a password for the whole site")),
        (PUBLIC, "tests/", "", None),
        (TOP, "shop/admin/", r#""deny": ["/admin/*"]"#, Some("app/shop/admin/.htaccess:1 asks for a password for /shop/admin/")),
        (TOP, "shop/admin/", r#""deny": ["/shop/admin/*"]"#, None),
        // Nobody knows which of them is the address.
        (UNKNOWN, "web/admin/", r#""deny": ["/admin/*"]"#, Some("app/web/admin/.htaccess:1 asks for a password for /web/admin/")),
        (UNKNOWN, "web/admin/", r#""deny": ["/*"]"#, None),
    ] {
        let found = of(&app(command, routes), &[("app/public/index.php", "<?php"), (&format!("app/{file}.htaccess"), PASSWORD)]);
        match said {
            Some(start) => refused(found, start, DOCS_URL),
            None => assert_eq!(found, Ok(()), "{file} {routes}"),
        }
    }
}

#[test]
fn a_build_of_the_packager_and_a_file_that_nobody_wrote() {
    let guarded = ("dist/members/.htaccess", PASSWORD);
    assert_eq!(of(&pages("[]"), &[("dist/index.html", "x"), guarded, (BUILD_MARKER, "")]), Ok(()), "its rules are the ones of these files");
    let large = "#".repeat(usize::try_from(MOST_BYTES).unwrap() + 1);
    refused(of(&pages("[]"), &[("dist/index.html", "x"), ("dist/.htaccess", &large)]), "dist/.htaccess cannot be read or is too large, and it may close the whole site", NOT_YET);
}
