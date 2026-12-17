use std::path::PathBuf;

use azul_storage::testing::TempDir;

use super::*;

fn walked(paths: &[&str]) -> Vec<Walked> {
    paths.iter().map(|path| Walked { path: (*path).to_string(), disk: PathBuf::new(), len: 0 }).collect()
}

#[test]
fn the_tree_answers_for_files_folders_indexes_and_php_files() {
    let files = walked(&["/a/b/c.html", "/a/index.html", "/index.php", "/lib/x.php", "/top.txt"]);
    let tree = Tree::new(&files);
    assert!(tree.has_file("/a/index.html") && !tree.has_file("/a"));
    assert!(tree.has_dir("/a") && tree.has_dir("/a/b") && tree.has_dir("/a/b/") && tree.has_dir("") && !tree.has_dir("/c"));
    assert!(tree.dir_has_php("") && tree.dir_has_php("/lib") && !tree.dir_has_php("/a"));
    let names = vec!["index.html".to_string()];
    assert!(tree.dir_has_index("/a", &names) && !tree.dir_has_index("/a/b", &names) && !tree.dir_has_index("", &names));
    assert_eq!(tree.files().len(), 5);
    assert!(!Tree::new(&[]).has_dir(""));
}

#[test]
fn a_private_key_block_is_found_in_every_form_and_a_certificate_is_not() {
    for head in ["-----BEGIN RSA PRIVATE KEY-----", "-----BEGIN PRIVATE KEY-----", "-----BEGIN OPENSSH PRIVATE KEY-----", "-----BEGIN EC PRIVATE KEY-----"] {
        let text = format!("# note\n{head}\nMIIE\n");
        assert_eq!(private_key_at(text.as_bytes()), Some(7), "{head}");
        assert_eq!(line_of(text.as_bytes(), 7), 2);
    }
    assert_eq!(private_key_at(b"-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----"), None);
    assert_eq!(private_key_at(b"-----BEGIN PUBLIC KEY-----\nabc"), None);
    assert_eq!(private_key_at(b"plain text"), None);
    assert_eq!(private_key_at(b"-----BEGIN "), None);
}

#[test]
fn wp_config_keys_that_hold_a_written_text_are_found_with_their_line() {
    let literal = b"<?php\ndefine( 'DB_NAME', 'wordpress' );\ndefine( 'DB_PASSWORD', 'hunter2' );\n";
    assert_eq!(wp_literal(literal), Some(("DB_PASSWORD", 3)));
    let salt = b"define(\"AUTH_SALT\",   \"put your unique phrase here\");";
    assert_eq!(wp_literal(salt), Some(("AUTH_SALT", 1)));
    let env = b"define('DB_PASSWORD', getenv('DB_PASSWORD'));\ndefine('DB_PASSWORD', '');\ndefine($name, hash_hmac('sha256', $name, $secret));\n";
    assert_eq!(wp_literal(env), None);
    let other = b"define('WP_DEBUG', 'on');\n// define('DB_PASSWORD', 'x')\n";
    assert_eq!(wp_literal(other), None);
}

#[test]
fn programs_of_this_computer_are_told_by_their_first_bytes() {
    assert_eq!(native_program(b"\x7fELF\x02\x01"), Some("an ELF program"));
    assert_eq!(native_program(&[0xcf, 0xfa, 0xed, 0xfe, 7, 0]), Some("a Mach-O program"));
    assert_eq!(native_program(&[0xfe, 0xed, 0xfa, 0xcf, 0]), Some("a Mach-O program"));
    let mut pe = vec![0u8; 80];
    pe[0] = b'M';
    pe[1] = b'Z';
    pe[60] = 64;
    pe[64..68].copy_from_slice(b"PE\0\0");
    assert_eq!(native_program(&pe), Some("a Windows program"));
    pe[64] = b'X';
    assert_eq!(native_program(&pe), None);
    assert_eq!(native_program(b"MZ short"), None);
    assert_eq!(native_program(b"<?php echo 1;"), None);
    assert_eq!(native_program(b"\x00asm\x01\x00\x00\x00"), None);
}

#[test]
fn links_of_html_are_found_with_their_lines_and_the_outside_is_skipped() {
    let lines = [
        "<link rel=\"stylesheet\" href=\"/assets/site.css\">",
        "<a href='about.html#top'>about</a>",
        "<img src=\"img/a%20b.png\">",
        "<a href=\"https://example.org/x\">out</a>",
        "<a href=\"mailto:me@example.org\">mail</a>",
        "<a href=\"//cdn.example.org/x.js\">cdn</a>",
        "<a href=\"#frag\">fragment</a>",
        "<form action=\"/send?x=1\">",
        "<a data-href=\"/skip\">data</a>",
        "<a href=\"../up.html\">up</a>",
        "<a HREF=\"/Upper.html\">upper</a>",
        "<a href=\"{{ url }}\">template</a>",
    ];
    let text = lines.join("\n");
    let found = html_links(text.as_bytes(), "/guide");
    assert_eq!(
        found,
        vec![
            (1, "/assets/site.css".to_string()),
            (2, "/guide/about.html".to_string()),
            (3, "/guide/img/a b.png".to_string()),
            (8, "/send".to_string()),
            (10, "/up.html".to_string()),
            (11, "/Upper.html".to_string()),
        ]
    );
}

#[test]
fn a_relative_link_that_climbs_out_of_the_site_is_dropped() {
    assert_eq!(relative_target("/a/b", "../../../x"), None);
    assert_eq!(relative_target("/a/b", "../x/./y"), Some("/a/x/y".to_string()));
    assert_eq!(relative_target("", "x/"), Some("/x/".to_string()));
}

#[test]
fn percent_codes_are_decoded_and_broken_ones_are_kept() {
    assert_eq!(percent_decode("a%20b%zz%4"), "a b%zz%4");
    assert_eq!(percent_decode("plain"), "plain");
    assert_eq!(percent_decode("%C3%A9"), "\u{e9}");
}

#[test]
fn times_are_written_as_sdt_toml_writes_them() {
    assert_eq!(seconds_text(30 * 86_400), "30d");
    assert_eq!(seconds_text(7200), "2h");
    assert_eq!(seconds_text(120), "2m");
    assert_eq!(seconds_text(90), "90s");
}

#[test]
fn the_root_folder_is_a_folder_and_a_missing_one_lists_the_folders_there() {
    let dir = TempDir::new("sdt-checks");
    std::fs::create_dir_all(dir.path().join("build")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join("file.txt"), b"x").unwrap();
    assert_eq!(check_root_dir(dir.path(), ".").unwrap(), dir.path().to_path_buf());
    assert_eq!(check_root_dir(dir.path(), "build").unwrap(), dir.path().join("build"));
    let missing = check_root_dir(dir.path(), "dist").unwrap_err();
    assert_eq!(missing.code, "sdt-pack-root");
    assert!(missing.detail.contains("root \"dist\" does not exist") && missing.detail.contains("the folders here are build"), "{missing}");
    assert!(!missing.detail.contains(".git"), "{missing}");
    let file = check_root_dir(dir.path(), "file.txt").unwrap_err();
    assert!(file.detail.contains("is a file, not a folder"), "{file}");
    let empty = TempDir::new("sdt-checks");
    let none = check_root_dir(empty.path(), "dist").unwrap_err();
    assert!(none.detail.contains("build the site first"), "{none}");
}
