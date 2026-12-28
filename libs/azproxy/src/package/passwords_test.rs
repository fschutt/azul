use super::*;
use crate::package::htaccess::Rules;

fn read(files: &[(&str, &str)]) -> Rules {
    let mut rules = Rules::default();
    for (dir, text) in files {
        rules.read(&format!("{}.htaccess", dir.trim_start_matches('/')), dir, text);
    }
    rules
}

/// The paths that need a sign-in for these files, or the sentence of the refusal.
fn closed_by(files: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let rules = read(files);
    settle(&rules.passwords, &rules.pages, &rules.fronts).map_err(|refusal| {
        assert_eq!(refusal.code, "pkg-password");
        refusal.text
    })
}

const BASIC: &str = "AuthType Basic\nAuthName \"Kasse\"\nAuthUserFile /home/anna/.htpasswd\nRequire valid-user\n";

#[test]
fn a_password_becomes_a_path_that_needs_a_sign_in() {
    for (files, require) in [
        (vec![("/", BASIC)], vec!["/*"]),
        (vec![("/kasse/", BASIC)], vec!["/kasse/*"]),
        (vec![("/kasse/", BASIC), ("/buch/2026/", BASIC)], vec!["/kasse/*", "/buch/2026/*"]),
        (vec![("/kasse/", BASIC), ("/", BASIC)], vec!["/*"]),
        // The rest was in the settings of the server.
        (vec![("/kasse/", "Require valid-user\n")], vec!["/kasse/*"]),
        (vec![("/kasse/", "AuthUserFile /home/anna/.htpasswd\n")], vec!["/kasse/*"]),
        (vec![("/kasse/", "AuthName x\n")], vec!["/kasse/*"]),
        (vec![("/kasse/", "<IfModule mod_auth_basic.c>\nAuthType Basic\nRequire user anna bert\n</IfModule>\n")], vec!["/kasse/*"]),
        (vec![("/kasse/", "Require ldap-group cn=kasse\n")], vec!["/kasse/*"]),
        // Files by name, at the top of the site.
        (vec![("/", "AuthType Basic\n<Files kasse-neu.php>\nRequire valid-user\n</Files>\n")], vec!["*/kasse-neu.php"]),
        (vec![("/", "<FilesMatch \"\\.(sql|csv)$\">\nRequire valid-user\n</FilesMatch>\n")], vec!["*.sql", "*.csv"]),
        (vec![("/", "<FilesMatch \"^(a|b)$\">\nRequire valid-user\n</FilesMatch>\n")], vec!["*/a", "*/b"]),
        (vec![("/", "AuthType None\nRequire all granted\n")], vec![]),
    ] {
        assert_eq!(closed_by(&files), Ok(require.iter().map(|path| (*path).to_string()).collect::<Vec<_>>()), "{files:?}");
        assert_eq!(read(&files).refused, [], "{files:?}");
    }
}

#[test]
fn files_without_a_pattern_are_refused() {
    let of = |regex: &str| format!("<FilesMatch \"{regex}\">\nRequire valid-user\n</FilesMatch>\n");
    for regex in ["^kasse", "kasse\\.php$", "^a|b$", "^kasse.php$", "\\.sql|\\.csv$", "^(index)\\.php$", "^index\\.php$", "\\.php$", "\\.(html|csv)$", "[ab]$", "\\.s?ql$"] {
        let said = closed_by(&[("/", &of(regex))]).unwrap_err();
        assert!(said.starts_with(".htaccess:2: this asks for a password for files in /, and azproxy has no pattern for them"), "{regex}: {said}");
    }
    assert!(closed_by(&[("/kasse/", &of("^a\\.php$"))]).unwrap_err().starts_with("kasse/.htaccess:2: "), "a file by name is for the whole site");
    assert!(closed_by(&[("/", "<Files *>\nRequire valid-user\n</Files>\n")]).is_err());
}

#[test]
fn two_folders_with_other_people_are_refused() {
    let anna = "AuthUserFile /home/anna/.htpasswd\nRequire user anna\n";
    for other in ["AuthUserFile /home/anna/.htpasswd\nRequire user Anna\n", "AuthUserFile /home/bert/.htpasswd\nRequire user anna\n", BASIC] {
        let said = closed_by(&[("/kasse/", anna), ("/buch/", other)]).unwrap_err();
        assert!(said.starts_with("buch/.htaccess:1: this lets other people in at /buch/* than kasse/.htaccess:1 does at /kasse/*"), "{said}");
        assert!(!said.contains("anna") && !said.contains("htpasswd"), "names and places of accounts stay out: {said}");
    }
    let turned = "Require user anna\nAuthUserFile /home/anna/.htpasswd\n";
    assert_eq!(closed_by(&[("/kasse/", anna), ("/buch/", turned)]).unwrap().len(), 2, "the order says nothing");
}

/// Apache asked for the password of the file that it answered with, whatever the address was.
#[test]
fn every_address_that_leads_to_a_closed_file_is_closed() {
    let top = "RewriteEngine On\nRewriteRule ^geld/?$ kasse/index.php [L]\nRewriteRule ^about/?$ about.php [L]\n";
    assert_eq!(closed_by(&[("/", top), ("/kasse/", BASIC)]).unwrap(), ["/kasse/*", "/geld"]);
    let by_name = format!("{top}<Files about.php>\n{BASIC}</Files>\n");
    assert_eq!(closed_by(&[("/", &by_name)]).unwrap(), ["*/about.php", "/about"]);
    let front = "RewriteEngine On\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteRule ^ kasse/index.php [L]\n";
    assert_eq!(closed_by(&[("/", front), ("/kasse/", BASIC)]).unwrap(), ["/*"], "the closed script answers for the whole site");
}

#[test]
fn more_paths_than_the_rule_takes_are_refused() {
    let dirs: Vec<String> = (0..=MAX_REQUIRE).map(|at| format!("/a{at}/")).collect();
    let files: Vec<(&str, &str)> = dirs.iter().map(|dir| (dir.as_str(), BASIC)).collect();
    assert!(closed_by(&files).unwrap_err().contains("access takes 64 paths"));
    assert_eq!(closed_by(&files[..MAX_REQUIRE]).unwrap().len(), MAX_REQUIRE);
    let long = format!("/{}/", "a".repeat(MAX_PATTERN));
    assert!(closed_by(&[(&long, BASIC)]).is_err());
    assert!(closed_by(&[("/a*b/", BASIC)]).is_err(), "a star in the name of a folder");
}

fn meta(more: &str) -> SiteMeta {
    let text = format!(r#"{{ "format": 3, "site": {{ "name": "P", "hosts": ["p.test"], "kind": "static" }}, "package": {{ "root": "dist" }} {more} }}"#);
    azlin_sdt::sitefile::parse(&text, env!("CARGO_PKG_VERSION")).unwrap_or_else(|error| panic!("{error}\n{text}")).meta
}

#[test]
fn a_password_that_the_overlay_left_out_is_named_until_something_closes_it() {
    let before = read(&[("/kasse/", BASIC), ("/", "<Files a.csv>\nRequire valid-user\n</Files>\n")]).passwords;
    let open = |more: &str| left_open(&before, &meta(more)).len();
    let said = left_open(&before, &meta(""));
    assert_eq!(said.len(), 2);
    assert!(said[0].starts_with("kasse/.htaccess:1 asks for a password, and the copy in the overlay does not: EVERYBODY gets /kasse/* now."), "{}", said[0]);
    assert!(said[0].ends_with(r#""access": { "mode": "passkeys", "require": ["/kasse/*"] } into .azproxy/azproxy.json"#), "{}", said[0]);
    for (more, left) in [
        (r#", "access": { "mode": "passkeys" }"#, 0),
        (r#", "access": { "mode": "team", "require": ["/kasse/*", "*/a.csv"] }"#, 0),
        (r#", "access": { "mode": "passkeys", "require": ["/kasse/*"] }"#, 1),
        (r#", "access": { "mode": "passkeys", "require": ["/kasse/alt/*"] }"#, 2),
    ] {
        assert_eq!(open(more), left, "{more}");
    }
    // What nobody gets needs no password. Only a site with an app says it so, and the check reads the same list.
    for (deny, preview_only, left) in [(["/kasse/*"].as_slice(), ["*/a.csv"].as_slice(), 0), (&["/k*"], &[], 1)] {
        let mut meta = meta("");
        let list = |patterns: &[&str]| patterns.iter().map(|pattern| (*pattern).to_string()).collect::<Vec<_>>();
        (meta.routes.deny, meta.routes.preview_only) = (list(deny), list(preview_only));
        assert_eq!(left_open(&before, &meta).len(), left, "{deny:?}");
    }
}
