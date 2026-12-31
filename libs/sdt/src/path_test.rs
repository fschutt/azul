use super::*;

const MAX: usize = 2048;

fn code(path: &str) -> &'static str {
    check_path(path, MAX).unwrap_err().code
}

#[test]
fn ordinary_paths_pass() {
    for path in ["/index.html", "/a/b/c.css", "/über/straße.html", "/a b/%41.txt", "/.well-known/x", "/a.b.c"] {
        assert!(check_path(path, MAX).is_ok(), "{path}");
    }
}

#[test]
fn a_path_that_does_not_start_with_a_slash_is_refused() {
    assert_eq!(code("index.html"), "sdt-reject-path-form");
    assert_eq!(code(""), "sdt-reject-path-form");
    assert_eq!(code("./a"), "sdt-reject-path-form");
}

#[test]
fn dot_segments_empty_segments_and_a_bare_slash_are_refused() {
    for path in ["/", "/a//b", "/a/", "/a/./b", "/a/../b", "/..", "/.", "//a"] {
        assert_eq!(code(path), "sdt-reject-path-segment", "{path}");
    }
}

#[test]
fn a_backslash_a_nul_and_control_characters_are_refused() {
    for path in ["/a\\b", "/a\0b", "/a\nb", "/a\tb", "/a\u{7f}b", "/a\u{85}b"] {
        assert_eq!(code(path), "sdt-reject-path-char", "{path:?}");
    }
}

#[test]
fn a_path_that_is_not_normal_form_c_is_refused() {
    // "e" and a combining acute accent: the same letter as U+00E9, in the other form
    assert_eq!(code("/caf\u{65}\u{301}.html"), "sdt-reject-path-nfc");
    assert!(check_path("/caf\u{e9}.html", MAX).is_ok());
}

#[test]
fn a_path_over_the_limit_is_refused_at_the_limit() {
    let at_limit = format!("/{}", "a".repeat(MAX - 1));
    assert!(check_path(&at_limit, MAX).is_ok());
    let over = format!("/{}", "a".repeat(MAX));
    assert_eq!(code(&over), "sdt-reject-path-length");
    assert!(check_path(&at_limit, 100).unwrap_err().detail.contains("path-bytes"));
}

#[test]
fn case_folding_makes_two_names_collide() {
    assert_eq!(fold("/Index.HTML"), fold("/index.html"));
    assert_ne!(fold("/a.html"), fold("/b.html"));
}

#[test]
fn the_folder_of_a_path_is_what_is_before_its_last_slash() {
    assert_eq!(folder("/a/b/c.html"), "/a/b");
    assert_eq!(folder("/c.html"), "");
}

#[test]
fn the_scope_holds_what_is_below_it_and_nothing_else() {
    assert!(inside_scope("/a.html", "/"));
    assert!(inside_scope("/docs/a.html", "/docs/"));
    assert!(!inside_scope("/docs", "/docs/"));
    assert!(!inside_scope("/docsx/a.html", "/docs/"));
    assert!(inside_scope("/docs", "/docs"));
    assert!(inside_scope("/docs/a.html", "/docs"));
    assert!(!inside_scope("/docsx/a.html", "/docs"));
    assert_eq!(scope_of("./").as_deref(), Some("/"));
    assert_eq!(scope_of("./docs/").as_deref(), Some("/docs/"));
    assert_eq!(scope_of("/docs/").as_deref(), Some("/docs/"));
    assert_eq!(scope_of("docs"), None);
}

#[test]
fn the_names_of_secrets_are_found_in_any_segment() {
    assert_eq!(secret_name("/.env"), Some(SecretName::Env));
    assert_eq!(secret_name("/app/.env"), Some(SecretName::Env));
    assert_eq!(secret_name("/keys/server.pem"), Some(SecretName::Pem));
    for key in ["/ssh/id_ed25519", "/id_rsa", "/id_rsa.pub", "/id_rsa_old.txt", "/id_ecdsa_sk", "/id_work", "/id_work.pub", "/id_work.bak", "/id_ed25519/a", "/id_anna.schmidt.ppk", "/id_github.com.ppk", "/id_work.PPK", "/id_ID.ppk", "/id_ID.key"] {
        assert_eq!(secret_name(key), Some(SecretName::SshKey), "{key}");
    }
    assert_eq!(secret_name("/.git/config"), Some(SecretName::Git));
    assert_eq!(secret_name("/sub/.git/HEAD"), Some(SecretName::Git));
    // A folder with the name of a key does not hide what is in it.
    assert_eq!(secret_name("/id_shop/.env"), Some(SecretName::Env));
    assert_eq!(secret_name("/ca.pem/.env"), Some(SecretName::Env));
    assert_eq!(secret_name("/ca.pem/.git/config"), Some(SecretName::Git));
    assert_eq!(secret_name("/ca.pem/id_rsa"), Some(SecretName::Pem));
    assert_eq!(secret_name("/id_shop/.git/config"), Some(SecretName::Git));
    assert_eq!(secret_name("/id_shop/server.pem"), Some(SecretName::Pem));
    for fine in ["/index.html", "/identity.html", "/env.js", "/.gitignore", "/pem.txt", "/.environment", "/vendor/nesbot/carbon/src/Carbon/Lang/id_ID.php", "/languages/id_ID/messages.mo", "/id_ID.mo", "/lib/id_map.php"] {
        assert_eq!(secret_name(fine), None, "{fine}");
    }
}

#[test]
fn the_other_files_of_the_env_family_copies_of_source_files_and_key_files_are_secrets_too() {
    for (paths, name) in [
        (&["/.env.production", "/app/.env.local", "/.ENV.prod", "/.env~", "/.env.bak", "/.env_old", "/.env.d/a"][..], SecretName::EnvOf),
        (&["/.svn/entries"], SecretName::Svn),
        (&["/a/.hg/store"], SecretName::Hg),
        (&["/index.php.bak", "/index.php~", "/.index.php.swp", "/a/config.inc.old", "/wp.php.orig", "/x.PHP.BAK", "/a.php.old2", "/a.php_old", "/a.php-bak1", "/config.yml.bak", "/php.ini~", "/dump.sql.save"], SecretName::SourceCopy),
        (&["/shop.p12", "/a/release.jks", "/id.kdbx", "/me.pfx"], SecretName::KeyBox),
        (&["/server.key", "/tls/a.KEY"], SecretName::KeyFile),
    ] {
        for path in paths {
            assert_eq!(secret_name(path), Some(name), "{path}");
        }
    }
    // The examples hold no values, and a copy of what everybody reads anyway is none of a source.
    for fine in ["/.env.example", "/.env.dist", "/.env.sample", "/env.production", "/.envrc.html", "/index.html.bak", "/app.js.orig", "/notes~", "/old/index.php", "/index.old.php", "/config.inc", "/gold.old", "/a_copy", "/monkey", "/keys/a.txt"] {
        assert_eq!(secret_name(fine), None, "{fine}");
    }
}

#[test]
fn what_no_visitor_gets_is_told_by_its_address() {
    for path in ["/.env", "/.env.production", "/.env.example", "/a/.env.local", "/.env/", "/.git/config", "/.GIT/HEAD", "/.svn/entries", "/.htaccess", "/a/.htpasswd", "/config.inc", "/CONFIG.INC", "/config.inc/x", "/a.phps", "/index.php.bak", "/index.php~", "/.index.php.swp", "/k.p12", "/lib/htpasswd", "/lib/HTPASSWD.txt", "/htpasswd.bak", "/htpasswd_2", "/users.htpasswd", "/lib/_htaccess", "/_htaccess.txt", "/_htpasswd", "/lib/php.ini.old"] {
        assert!(never_sent(path), "{path}");
    }
    for path in ["/", "/index.php", "/.well-known/acme-challenge/x", "/environment", "/.environment", "/user/project.git/info/refs", "/a.html", "/increase", "/inc/a.css", "/lib/cacerts.pem", "/\u{fc}\u{fc}/a", "/htpasswd/", "/htpasswd-generator", "/tools/htpasswd.php", "/htpasswd.html", "/htaccess", "/get/htaccess.txt", "/_html/a.css"] {
        assert!(!never_sent(path), "{path}");
    }
}

#[test]
fn text_types_carry_the_charset_and_wasm_is_wasm() {
    assert_eq!(content_type("/index.html"), "text/html; charset=utf-8");
    assert_eq!(content_type("/install.sh"), "text/plain; charset=utf-8");
    assert_eq!(content_type("/a/style.CSS"), "text/css; charset=utf-8");
    assert_eq!(content_type("/app.js"), "text/javascript; charset=utf-8");
    assert_eq!(content_type("/run.wasm"), "application/wasm");
    assert_eq!(content_type("/logo.svg"), "image/svg+xml");
    assert_eq!(content_type("/photo.jpeg"), "image/jpeg");
    assert_eq!(content_type("/data.json"), "application/json");
    assert_eq!(content_type("/unknown.xyz"), "application/octet-stream");
    assert_eq!(content_type("/noextension"), "application/octet-stream");
    assert_eq!(content_type("/.hidden"), "application/octet-stream");
}

#[test]
fn an_address_names_a_file_by_an_ending_that_is_known_and_no_page() {
    for file in ["/assets/app.js", "/APP.CSS", "/app.js.map", "/logo.png", "/a/font.woff2", "/run.wasm", "/robots.txt", "/data.json", "/favicon.ico", "/old.eot", "/blog.data", "/assets/model.GLB", "/setup.7z"] {
        assert!(names_file(file, &[]), "{file}");
    }
    for page in ["/", "/about", "/about/", "/about.html", "/a.HTM", "/user/jane.doe", "/v1.2", "/assets/42", "/.well-known", "/a.js/b", "/.json"] {
        assert!(!names_file(page, &[]), "{page}");
    }
    let types = [("doe".to_string(), "application/x-doe".to_string()), ("txt".to_string(), "Text/HTML".to_string())];
    assert!(names_file("/user/jane.doe", &types) && !names_file("/robots.txt", &types), "the types of the site come first");
}
