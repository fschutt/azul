use azul_storage::testing::TempDir;

use super::*;

fn put(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn paths(walked: &Walk) -> Vec<&str> {
    walked.files.iter().map(|file| file.path.as_str()).collect()
}

fn none() -> Excludes {
    Excludes::new(&[]).unwrap()
}

#[test]
fn the_files_come_back_sorted_with_a_slash_in_front() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "index.html", b"<h1>x</h1>");
    put(dir.path(), "docs/b.css", b"b");
    put(dir.path(), "docs/a.css", b"a");
    fs::create_dir_all(dir.path().join("empty")).unwrap();
    let walked = walk(dir.path(), &none(), &[], &Limits::default()).unwrap();
    assert_eq!(paths(&walked), ["/docs/a.css", "/docs/b.css", "/index.html"]);
    assert_eq!(walked.total, 12);
    assert_eq!(walked.files[2].len, 10);
}

#[test]
fn the_finder_file_and_the_named_top_file_are_left_out() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "sdt.toml", b"format = 2");
    put(dir.path(), ".DS_Store", b"junk");
    put(dir.path(), "docs/.DS_Store", b"junk");
    put(dir.path(), "docs/sdt.toml", b"kept");
    put(dir.path(), "index.html", b"x");
    let walked = walk(dir.path(), &none(), &["sdt.toml"], &Limits::default()).unwrap();
    assert_eq!(paths(&walked), ["/docs/sdt.toml", "/index.html"]);
}

#[test]
fn exclude_patterns_leave_out_files_and_whole_folders_without_entering_them() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "index.html", b"x");
    put(dir.path(), "app.js.map", b"m");
    put(dir.path(), "sub/app.js.map", b"m");
    put(dir.path(), "drafts/a.html", b"d");
    put(dir.path(), "drafts/deep/b.html", b"d");
    put(dir.path(), "wp-content/uploads/2026/a.png", b"p");
    put(dir.path(), "wp-content/themes/t.css", b"t");
    put(dir.path(), "cache/x", b"c");
    let excludes = Excludes::new(&["*.map".to_string(), "/drafts/*".to_string(), "wp-content/uploads/*".to_string(), "cache".to_string()]).unwrap();
    let walked = walk(dir.path(), &excludes, &[], &Limits::default()).unwrap();
    assert_eq!(paths(&walked), ["/index.html", "/wp-content/themes/t.css"]);
}

#[test]
fn a_pattern_that_cannot_be_read_names_the_key_and_gives_an_example() {
    let error = Excludes::new(&["/a/*/b".to_string()]).unwrap_err();
    assert_eq!(error.code, "sdt-toml-value");
    assert!(error.detail.contains("[package] exclude"), "{error}");
    assert!(error.detail.contains("examples:"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_link_is_refused_with_its_path_and_the_way_out() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "index.html", b"x");
    std::os::unix::fs::symlink("/etc/hostname", dir.path().join("host.txt")).unwrap();
    let error = walk(dir.path(), &none(), &[], &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-folder-link");
    assert!(error.detail.contains("host.txt"), "{error}");
    assert!(error.detail.contains("[package] exclude"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_link_that_a_pattern_names_is_left_out() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "index.html", b"x");
    std::os::unix::fs::symlink("/etc/hostname", dir.path().join("host.txt")).unwrap();
    std::os::unix::fs::symlink("/etc", dir.path().join("etc-link")).unwrap();
    let excludes = Excludes::new(&["host.txt".to_string(), "/etc-link".to_string()]).unwrap();
    let walked = walk(dir.path(), &excludes, &[], &Limits::default()).unwrap();
    assert_eq!(paths(&walked), ["/index.html"]);
}

#[test]
fn the_cap_of_entries_names_the_setting_and_a_value_that_holds_the_folder() {
    let dir = TempDir::new("sdt-walk");
    for at in 0..5 {
        put(dir.path(), &format!("f{at}.txt"), b"x");
    }
    let mut limits = Limits::default();
    limits.entries = 4;
    let error = walk(dir.path(), &none(), &[], &limits).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("--limit entries="), "{error}");
    assert!(error.detail.contains("[package] exclude"), "{error}");
}

#[test]
fn the_cap_of_one_file_and_of_all_files_name_their_settings() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "big.bin", &[1u8; 3000]);
    put(dir.path(), "small.bin", &[1u8; 10]);
    let mut limits = Limits::default();
    limits.entry_bytes = 2000;
    let error = walk(dir.path(), &none(), &[], &limits).unwrap_err();
    assert!(error.detail.contains("big.bin") && error.detail.contains("--limit entry-bytes="), "{error}");
    let mut limits = Limits::default();
    limits.unpacked_bytes = 2000;
    let error = walk(dir.path(), &none(), &[], &limits).unwrap_err();
    assert!(error.detail.contains("--limit unpacked-bytes="), "{error}");
}

#[test]
fn a_path_over_the_cap_of_path_bytes_names_the_setting() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), &format!("{}.txt", "n".repeat(60)), b"x");
    let mut limits = Limits::default();
    limits.path_bytes = 32;
    let error = walk(dir.path(), &none(), &[], &limits).unwrap_err();
    assert!(error.detail.contains("--limit path-bytes="), "{error}");
}

#[test]
fn two_names_that_a_disk_that_folds_case_holds_as_one_are_refused_naming_both() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "img/Logo.png", b"a");
    put(dir.path(), "img/logo.png", b"b");
    if fs::read_dir(dir.path().join("img")).unwrap().count() < 2 {
        return;
    }
    let error = walk(dir.path(), &none(), &[], &Limits::default()).unwrap_err();
    assert_eq!(error.code, "sdt-pack-twin");
    assert!(error.detail.contains("img/Logo.png") && error.detail.contains("img/logo.png"), "{error}");
    assert!(error.detail.contains("rename one"), "{error}");
}

#[test]
fn a_name_that_is_not_in_normal_form_c_is_refused_with_the_way_out() {
    let dir = TempDir::new("sdt-walk");
    let decomposed = "cafe\u{301}.txt";
    put(dir.path(), decomposed, b"a");
    let found = fs::read_dir(dir.path()).unwrap().count();
    if found != 1 {
        return;
    }
    // Some disks store names in normal form D and hand back normal form D; others keep the name as it was written.
    match walk(dir.path(), &none(), &[], &Limits::default()) {
        Err(error) => assert!(error.detail.ends_with("rename the file"), "{error}"),
        Ok(walked) => assert_eq!(walked.files.len(), 1),
    }
}

#[test]
fn the_plain_content_reads_the_file_again_and_refuses_another_length() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "a.txt", b"hello");
    let walked = walk(dir.path(), &none(), &[], &Limits::default()).unwrap();
    let content = walked.files[0].content(&Limits::default());
    assert_eq!(content.len().unwrap(), 5);
    assert_eq!(content.read().unwrap(), b"hello");
    put(dir.path(), "a.txt", b"hello world");
    let error = content.read().unwrap_err();
    assert_eq!(error.code, "sdt-input-changed");
    assert!(error.detail.contains("a.txt"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_file_swapped_for_a_link_after_the_walk_is_not_read() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "a.txt", b"hello");
    put(dir.path(), "secret.txt", b"hello");
    let walked = walk(dir.path(), &none(), &[], &Limits::default()).unwrap();
    let content = walked.files[0].content(&Limits::default());
    fs::remove_file(dir.path().join("a.txt")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret.txt"), dir.path().join("a.txt")).unwrap();
    assert_eq!(content.read().unwrap_err().code, "sdt-folder-link");
}

#[test]
fn secret_names_are_refused_unless_the_owner_names_them() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), "index.html", b"x");
    put(dir.path(), ".env", b"K=V");
    put(dir.path(), ".env.example", b"K=");
    put(dir.path(), "keys/server.pem", b"p");
    let walked = walk(dir.path(), &none(), &[], &Limits::default()).unwrap();
    let label = |path: &str| path[1..].to_string();
    let error = check_secret_names(&walked.files, &[], &label).unwrap_err();
    assert_eq!(error.code, "sdt-secret-name");
    assert!(error.detail.contains(".env looks like a secret") || error.detail.contains("keys/server.pem looks like a secret"), "{error}");
    assert!(error.detail.contains("1 more files"), "{error}");
    assert!(error.detail.contains("allow = [\"/"), "{error}");
    let allow = vec!["/.env".to_string(), "/keys/".to_string()];
    check_secret_names(&walked.files, &allow, &label).unwrap();
    let only_env = vec!["/.env".to_string()];
    let error = check_secret_names(&walked.files, &only_env, &label).unwrap_err();
    assert!(error.detail.contains("keys/server.pem looks like a secret (it matches *.pem)"), "{error}");
}

#[test]
fn a_declaration_file_of_the_old_form_names_where_it_went() {
    let dir = TempDir::new("sdt-walk");
    put(dir.path(), ".sdt-app.json", b"{}");
    let error = check_old_declaration(dir.path(), dir.path()).unwrap_err();
    assert!(error.detail.contains(".sdt-app.json moved into sdt.toml"), "{error}");
    assert!(error.detail.contains("[client.app]"), "{error}");
    let clean = TempDir::new("sdt-walk");
    check_old_declaration(clean.path(), clean.path()).unwrap();
}
