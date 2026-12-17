use super::*;
use crate::scratch::Scratch;
use crate::clock::now_ms;

fn folder(name: &str, files: &[(&str, &[u8])]) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("pack-{name}-{}-{}", std::process::id(), now_ms())));
    for (file, bytes) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    root
}

#[test]
fn the_files_come_in_the_order_of_their_paths_whatever_order_they_were_made_in() {
    let a = folder("order-a", &[("src/b.rs", b"fn b() {}\n"), ("Cargo.toml", b"[package]\n"), ("src/a.rs", b"fn a() {}\n")]);
    let b = folder("order-b", &[("src/a.rs", b"fn a() {}\n"), ("src/b.rs", b"fn b() {}\n"), ("Cargo.toml", b"[package]\n")]);
    let (one, two) = (build(&a, DEFAULT_MAX_BYTES).unwrap(), build(&b, DEFAULT_MAX_BYTES).unwrap());
    assert_eq!(one.text, two.text);
    assert_eq!(one.sha384().unwrap(), two.sha384().unwrap());
    let names: Vec<&str> = one.text.lines().filter(|l| l.starts_with("=== ")).collect();
    assert_eq!(names, ["=== Cargo.toml (10 bytes) ===", "=== src/a.rs (10 bytes) ===", "=== src/b.rs (10 bytes) ==="]);
    assert!(one.text.starts_with("AZCI-CONTEXT-PACK 1\nfiles: 3\n== repo map ==\nCargo.toml 10\nsrc/a.rs 10\nsrc/b.rs 10\n== files ==\n"), "{}", one.text);
}

#[test]
fn the_pack_holds_no_path_of_this_computer_and_no_time() {
    let root = folder("plain", &[("a.txt", b"hello")]);
    let pack = build(&root, DEFAULT_MAX_BYTES).unwrap();
    assert!(!pack.text.contains(root.to_str().unwrap()));
    // a file without a final newline gets one, so that the next header starts a line
    assert!(pack.text.ends_with("=== a.txt (5 bytes) ===\nhello\n"), "{}", pack.text);
}

#[test]
fn one_changed_byte_changes_the_hash() {
    let a = folder("hash-a", &[("a.txt", b"hello\n")]);
    let b = folder("hash-b", &[("a.txt", b"hellp\n")]);
    let (one, two) = (build(&a, DEFAULT_MAX_BYTES).unwrap(), build(&b, DEFAULT_MAX_BYTES).unwrap());
    assert_ne!(one.sha384().unwrap(), two.sha384().unwrap());
    assert!(one.sha384().unwrap().starts_with("sha384:"));
}

#[test]
fn secrets_binaries_big_files_links_and_the_folders_that_are_not_ours_are_left_out_with_a_count() {
    let big = vec![b'x'; (LARGEST_FILE + 1) as usize];
    let root = folder(
        "left-out",
        &[
            ("ok.rs", b"fn main() {}\n"),
            (".env", b"TOKEN=1\n"),
            (".env.local", b"TOKEN=2\n"),
            ("deploy/server.pem", b"-----BEGIN-----\n"),
            ("deploy/client_secret.json", b"{}\n"),
            ("id_ed25519", b"key\n"),
            ("data.bin", b"abc\0def"),
            ("latin1.txt", b"caf\xe9\n"),
            ("big.txt", big.as_slice()),
            (".git/config", b"[core]\n"),
            ("target/debug/x", b"x\n"),
            ("node_modules/y/index.js", b"y\n"),
            (".github/workflows/ci.yml", b"on: push\n"),
        ],
    );
    let pack = build(&root, DEFAULT_MAX_BYTES).unwrap();
    assert_eq!(pack.files, 2, "{}", pack.text);
    assert!(pack.text.contains("=== ok.rs ") && pack.text.contains("=== .github/workflows/ci.yml "));
    for secret in ["TOKEN", "BEGIN", "client_secret"] {
        assert!(!pack.text.contains(secret), "{secret}");
    }
    assert_eq!(pack.left_out["with the name of a secret"], 5);
    assert_eq!(pack.left_out["no text"], 2);
    assert_eq!(pack.left_out["too large"], 1);
    assert!(!pack.left_out.contains_key("links"));
    let summary = pack.summary().unwrap();
    assert!(summary.contains("left out: ") && summary.contains("5 with the name of a secret"), "{summary}");
}

#[cfg(unix)]
#[test]
fn a_link_is_counted_and_not_followed() {
    let root = folder("link", &[("a.txt", b"a\n")]);
    std::os::unix::fs::symlink("a.txt", root.join("b.txt")).unwrap();
    let pack = build(&root, DEFAULT_MAX_BYTES).unwrap();
    assert_eq!(pack.files, 1);
    assert_eq!(pack.left_out["links"], 1);
}

#[test]
fn what_passes_the_cap_is_left_out_whole_and_counted() {
    let page = "a".repeat(500);
    let files: Vec<(String, Vec<u8>)> = (0..20).map(|n| (format!("f{n:02}.txt"), page.clone().into_bytes())).collect();
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let root = folder("cap", &borrowed);
    let pack = build(&root, 4_000).unwrap();
    assert!(pack.files > 0 && pack.files < 20, "{}", pack.files);
    assert!(pack.bytes() <= 4_000, "{}", pack.bytes());
    assert_eq!(pack.left_out["over the cap of the pack"], 20 - pack.files);
    // the files that fit are the first ones by path
    assert!(pack.text.contains("=== f00.txt ") && !pack.text.contains("=== f19.txt "));
}

#[test]
fn the_summary_says_model_output_for_the_tokens_and_names_the_hash() {
    let root = folder("summary", &[("a.txt", &[b'a'; 400])]);
    let pack = build(&root, DEFAULT_MAX_BYTES).unwrap();
    let summary = pack.summary().unwrap();
    assert!(summary.starts_with(&format!("context pack: 1 files, {} bytes, about {} tokens (model output", pack.bytes(), pack.tokens())), "{summary}");
    assert!(summary.contains(&pack.sha384().unwrap()), "{summary}");
}

#[test]
fn the_command_refuses_a_missing_folder_and_a_file_that_is_there_and_takes_a_number_or_nothing() {
    assert!(command(&["/no/such/folder/here".to_string()]).unwrap_err().contains("no folder"));
    assert!(command(&["--max-bytes".to_string(), "many".to_string()]).unwrap_err().contains("takes a number"));
    assert!(command(&["--nope".to_string()]).unwrap_err().contains("unknown option"));
    let root = folder("command", &[("a.txt", b"a\n"), ("pack.txt", b"mine\n")]);
    let out = root.join("pack.txt");
    let why = command(&[root.display().to_string(), "--out".to_string(), out.display().to_string()]).unwrap_err();
    assert!(why.contains("pack.txt"), "{why}");
    assert_eq!(fs::read_to_string(&out).unwrap(), "mine\n");
    let fresh = root.join("fresh.txt");
    assert_eq!(command(&[root.display().to_string(), "--out".to_string(), fresh.display().to_string()]), Ok(0));
    assert!(fs::read_to_string(&fresh).unwrap().starts_with("AZCI-CONTEXT-PACK 1\n"));
}
