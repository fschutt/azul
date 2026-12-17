//! The list of the files a `codegen` run reads and its key: the one reading function, the key text, `inputs.json`, and the two checks
//! that no input is forgotten (a rule over the sources of the command, and, where `strace` is installed, a run of the real command
//! whose opened files are compared with the list it wrote).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::codegen::v2::generator::CodegenOptions;
use crate::codegen::v2::run::run_command;

/// The SHA-256 of the three bytes `abc` (FIPS 180-2).
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn binary(hash: &str) -> BinaryId {
    BinaryId { name: String::from("azul-doc"), bytes: 1000, sha256_of_parts: hash.to_string() }
}

#[test]
fn a_file_that_was_read_is_listed_with_its_path_its_size_and_its_sha256() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("api.json"), "abc").expect("the file");

    let mut log = InputLog::new(root.path());
    let bytes = log.read(&root.path().join("api.json")).expect("the file is read");
    assert_eq!(bytes, b"abc");
    assert_eq!(log.files(), [InputFile { path: String::from("api.json"), bytes: 3, sha256: ABC.to_string() }]);
}

#[test]
fn the_same_file_read_twice_is_listed_once_and_a_file_that_changed_in_between_is_refused() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let file = root.path().join("api.json");
    fs::write(&file, "abc").expect("the file");

    let mut log = InputLog::new(root.path());
    log.read(&file).expect("the first read");
    log.read(&file).expect("the second read");
    assert_eq!(log.files().len(), 1);

    fs::write(&file, "abd").expect("the file changes");
    let refusal = log.read(&file).expect_err("the file is not the one that was hashed");
    assert!(refusal.to_string().contains("changed while the run was reading it"), "{refusal}");
}

#[test]
fn a_file_that_is_missing_is_refused_with_its_path() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let mut log = InputLog::new(root.path());
    let refusal = log.read(&root.path().join("api.json")).expect_err("there is no such file");
    assert!(refusal.to_string().contains("api.json"), "{refusal}");
}

#[test]
fn a_file_below_the_root_is_listed_with_slashes_and_one_outside_by_its_whole_path() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let outside = tempfile::tempdir().expect("another folder");
    fs::create_dir_all(root.path().join("doc/templates")).expect("folders");
    fs::write(root.path().join("doc/templates/page.html"), "x").expect("the file");
    fs::write(outside.path().join("other.txt"), "y").expect("the file");

    let mut log = InputLog::new(root.path());
    log.read(&root.path().join("doc/templates/page.html")).expect("read");
    log.read(&outside.path().join("other.txt")).expect("read");
    let paths: Vec<String> = log.files().into_iter().map(|f| f.path).collect();
    assert!(paths.contains(&String::from("doc/templates/page.html")), "{paths:?}");
    assert!(paths.iter().any(|p| p.ends_with("other.txt") && p.starts_with(&outside.path().to_string_lossy().replace('\\', "/"))), "{paths:?}");
}

#[test]
fn the_key_changes_with_the_group_the_binary_and_every_input_and_not_with_the_order_of_the_reads() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("a.txt"), "one").expect("file");
    fs::write(root.path().join("b.txt"), "two").expect("file");
    let (a, b) = (root.path().join("a.txt"), root.path().join("b.txt"));

    let key_of = |first: &Path, second: &Path, binary_hash: &str, group: &str| {
        let mut log = InputLog::new(root.path());
        log.use_binary(binary(binary_hash));
        log.read(first).expect("read");
        log.read(second).expect("read");
        log.key(group).expect("a key")
    };
    let base = key_of(&a, &b, "11", "all");
    assert_eq!(base.len(), 64, "SHA-256 as hex");
    assert_eq!(base, key_of(&b, &a, "11", "all"), "the order of the reads does not matter");
    assert_ne!(base, key_of(&a, &b, "22", "all"), "another binary is another key");
    assert_ne!(base, key_of(&a, &b, "11", "rust"), "another group is another key");

    fs::write(&b, "three").expect("the input changes");
    assert_ne!(base, key_of(&a, &b, "11", "all"), "another input is another key");
}

#[test]
fn the_key_of_a_log_without_the_binary_is_refused() {
    let log = InputLog::new(Path::new("/nowhere"));
    assert!(log.key("all").is_err());
    assert!(log.inputs_json("all").is_err());
}

#[test]
fn the_key_text_names_the_group_the_binary_and_the_sorted_inputs() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("b.txt"), "abc").expect("file");
    fs::write(root.path().join("a.txt"), "abc").expect("file");
    let mut log = InputLog::new(root.path());
    log.use_binary(binary("beef"));
    log.read(&root.path().join("b.txt")).expect("read");
    log.read(&root.path().join("a.txt")).expect("read");
    assert_eq!(
        log.key_text("all").expect("text"),
        format!("azul-doc-codegen 1\ngroup all\nbinary beef\ninput a.txt {ABC}\ninput b.txt {ABC}\n")
    );
}

#[test]
fn inputs_json_holds_the_key_the_binary_by_name_and_the_inputs_and_no_path_of_this_machine() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("api.json"), "abc").expect("file");
    let mut log = InputLog::new(root.path());
    log.use_binary(binary("beef"));
    log.read(&root.path().join("api.json")).expect("read");

    let text = log.inputs_json("all").expect("the list");
    let document: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(document["key"], log.key("all").expect("key"));
    assert_eq!(document["command"], "codegen all");
    assert_eq!(document["binary"]["name"], "azul-doc");
    assert_eq!(document["binary"]["sha256_of_parts"], "beef");
    assert_eq!(document["inputs"][0]["path"], "api.json");
    assert_eq!(document["inputs"][0]["sha256"], ABC);
    assert!(!text.contains(&root.path().to_string_lossy().into_owned()), "no folder of this machine in\n{text}");
    assert!(text.ends_with("}\n"));
}

/// The hash of `bytes` as `BinaryId` describes it, made one part after the other with the plain SHA-256 of `sha256_hex`.
fn hash_of_parts(bytes: &[u8]) -> String {
    let mut text = Vec::new();
    text.extend_from_slice(&(BINARY_PART_BYTES as u64).to_le_bytes());
    text.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    for part in bytes.chunks(BINARY_PART_BYTES) {
        let digest = sha256_hex(part);
        for pair in digest.as_bytes().chunks(2) {
            text.push(u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex digit"));
        }
    }
    sha256_hex(&text)
}

#[test]
fn the_binary_of_the_run_is_hashed_in_parts_and_listed_by_its_file_name() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("azul-doc"), "abc").expect("a binary");
    let mut log = InputLog::new(root.path());
    let id = log.fingerprint_binary_at(&root.path().join("azul-doc")).expect("the binary is read");
    assert_eq!(id, BinaryId { name: String::from("azul-doc"), bytes: 3, sha256_of_parts: hash_of_parts(b"abc") });
    assert!(log.files().is_empty(), "the binary is not one of the inputs of the list");
    assert_eq!(log.binary(), Some(&id));
}

#[test]
fn the_hash_of_a_binary_is_the_same_on_one_thread_and_on_many_and_follows_every_byte() {
    let root = tempfile::tempdir().expect("a temporary folder");
    // two whole parts and a short one, with bytes that differ from part to part
    let mut bytes: Vec<u8> = (0..(2 * BINARY_PART_BYTES + 5)).map(|i| (i % 251) as u8).collect();
    let path = root.path().join("azul-doc");
    fs::write(&path, &bytes).expect("a binary");
    let expected = hash_of_parts(&bytes);
    for threads in [1, 2, 3, 8, 64, 0] {
        let mut log = InputLog::new(root.path());
        let id = log.fingerprint_binary_with(&path, threads).expect("the binary is read");
        assert_eq!((id.bytes, id.sha256_of_parts.as_str()), (bytes.len() as u64, expected.as_str()), "{threads} threads");
    }
    // the last byte and the first byte of a later part both change the hash
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&path, &bytes).expect("a binary");
    let mut log = InputLog::new(root.path());
    assert_ne!(log.fingerprint_binary_with(&path, 4).expect("read").sha256_of_parts, expected);
    bytes[last] ^= 1;
    bytes[BINARY_PART_BYTES] ^= 1;
    fs::write(&path, &bytes).expect("a binary");
    assert_ne!(log.fingerprint_binary_with(&path, 4).expect("read").sha256_of_parts, expected);
}

#[test]
fn a_binary_of_exactly_one_part_and_an_empty_one_are_hashed() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let path = root.path().join("azul-doc");
    for len in [0usize, 1, BINARY_PART_BYTES, BINARY_PART_BYTES + 1] {
        let bytes = vec![7u8; len];
        fs::write(&path, &bytes).expect("a binary");
        let mut log = InputLog::new(root.path());
        let id = log.fingerprint_binary_with(&path, 3).expect("the binary is read");
        assert_eq!((id.bytes, id.sha256_of_parts), (len as u64, hash_of_parts(&bytes)), "{len} bytes");
    }
    let mut log = InputLog::new(root.path());
    assert!(log.fingerprint_binary_with(&root.path().join("missing"), 2).is_err());
}

// ---------------------------------------------------------------------------------------------
// No input is forgotten
// ---------------------------------------------------------------------------------------------

/// Every source file of the command that is not a test: the folder of the generators and the files of the command around them.
fn command_sources() -> Vec<(PathBuf, String)> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/codegen");
    let mut found = Vec::new();
    for entry in walkdir::WalkDir::new(&base).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // the modules that exist only under `cfg(test)` (see mod.rs) and the test files themselves
        let is_test = name.ends_with("_test.rs") || name == "bug_classes.rs" || name == "native_optionals.rs";
        if path.extension().is_some_and(|e| e == "rs") && !is_test {
            let text = fs::read_to_string(path).expect("a source file");
            found.push((path.strip_prefix(&base).expect("below the base").to_path_buf(), without_test_modules(&text)));
        }
    }
    found.sort();
    found
}

/// `text` without its `#[cfg(test)] mod name { ... }` blocks (a test module of a source file is at its end).
fn without_test_modules(text: &str) -> String {
    let mut kept = String::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let is_inline_test_module = line.trim() == "#[cfg(test)]"
            && lines.peek().is_some_and(|next| {
                let next = next.trim_start();
                (next.starts_with("mod ") || next.starts_with("pub mod ")) && next.trim_end().ends_with('{')
            });
        if is_inline_test_module {
            break;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

/// The ways a source file opens or lists a file or reads the environment.
const READ_APIS: [&str; 9] = [
    "fs::read(",
    "fs::read_to_string(",
    "fs::read_dir(",
    "File::open(",
    "OpenOptions",
    "env::var",
    "env::args",
    "env::current_dir",
    "WalkDir",
];

#[test]
fn only_the_reading_function_opens_an_input_and_only_the_writer_and_the_folder_check_touch_the_outputs() {
    // inputs.rs reads the inputs; outputs.rs reads the files it is about to replace and the list of the earlier run; generator.rs
    // looks into the output folder before a run (`check_folder`). Nothing else of the command opens a file.
    let allowed = ["inputs.rs", "outputs.rs", "generator.rs"];
    let mut offenders = Vec::new();
    for (path, text) in command_sources() {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if allowed.contains(&name.as_str()) && path.components().count() == 2 {
            continue;
        }
        for api in READ_APIS {
            if text.contains(api) {
                offenders.push(format!("{} uses {api}", path.display()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "a file the command reads must go through InputLog::read (doc/src/codegen/v2/inputs.rs), so that inputs.json lists it and the key covers it:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn inputs_rs_opens_a_file_in_one_place_and_the_writer_reads_no_input() {
    let sources = command_sources();
    let text_of = |name: &str| -> String {
        sources.iter().find(|(path, _)| path.as_path() == Path::new(name)).map(|(_, t)| t.clone()).expect("the source file")
    };
    let inputs = text_of("v2/inputs.rs");
    assert_eq!(inputs.matches("File::open(").count(), 1, "one place opens a file for reading");
    assert!(!inputs.contains("fs::read"), "the reading function is the one `File::open`");
    for name in ["v2/outputs.rs", "v2/steps.rs", "v2/run.rs"] {
        assert!(!text_of(name).contains("File::open("), "{name} opens no file");
    }
}

/// The line of a strace log: the path of an `openat`/`open` call, and whether it opens a file for reading (a plain read of a file: no
/// write, no create, no folder listing).
fn opened_for_reading(line: &str) -> Option<String> {
    let call = line.find("openat(").map(|i| (i, "openat(")).or_else(|| line.find(" open(").map(|i| (i + 1, "open(")))?;
    let args = &line[call.0 + call.1.len()..];
    let quoted = args.split_once('"')?.1;
    let (path, flags) = quoted.split_once('"')?;
    if line.contains("= -1") {
        return None;
    }
    let writes = ["O_WRONLY", "O_RDWR", "O_CREAT", "O_TRUNC", "O_DIRECTORY", "O_PATH"].iter().any(|f| flags.contains(f));
    (!writes).then(|| path.to_string())
}

#[test]
fn the_strace_line_parser_knows_a_read_from_a_write_a_listing_and_a_failed_open() {
    let read = r#"1234 openat(AT_FDCWD, "/work/api.json", O_RDONLY|O_CLOEXEC) = 5"#;
    assert_eq!(opened_for_reading(read).as_deref(), Some("/work/api.json"));
    let write = r#"1234 openat(AT_FDCWD, "/work/out/azul.h", O_WRONLY|O_CREAT|O_TRUNC|O_CLOEXEC, 0666) = 6"#;
    assert_eq!(opened_for_reading(write), None);
    let listing = r#"1234 openat(AT_FDCWD, "/work/out", O_RDONLY|O_NONBLOCK|O_CLOEXEC|O_DIRECTORY) = 7"#;
    assert_eq!(opened_for_reading(listing), None);
    let failed = r#"1234 openat(AT_FDCWD, "/work/missing", O_RDONLY|O_CLOEXEC) = -1 ENOENT (No such file or directory)"#;
    assert_eq!(opened_for_reading(failed), None);
}

fn strace_is_installed() -> bool {
    Command::new("strace").arg("-V").output().is_ok_and(|out| out.status.success())
}

/// The child of the next test: runs the Rust group of the command in the project named by `AZ_CODEGEN_PROBE_PROJECT`, writes the list
/// it recorded to `recorded.json` in that project, and ends. It does nothing when it is run on its own.
#[test]
#[ignore = "started by the next test under strace"]
fn probe_the_command_in_the_project_named_by_the_environment() {
    let Some(project) = std::env::var_os("AZ_CODEGEN_PROBE_PROJECT").map(PathBuf::from) else {
        return;
    };
    let outcome = run_command(&project, &project.join("api.json"), &["--only", "rust"]).expect("the command runs");
    let recorded = serde_json::to_string(&outcome.inputs).expect("the list is JSON");
    fs::write(project.join("recorded.json"), recorded).expect("the list is written");
}

#[test]
fn the_files_the_command_opens_for_reading_are_the_files_it_lists_as_inputs() {
    if !strace_is_installed() {
        // without strace the two rules above are the check: no source of the command opens a file but the reading function
        eprintln!("strace is not installed: the source rules above check that no input is forgotten on this machine");
        return;
    }
    let project = tempfile::tempdir().expect("a temporary project");
    let root = fs::canonicalize(project.path()).expect("the project folder");
    fs::write(root.join("api.json"), include_str!("../../../../api.json")).expect("api.json");
    let log = root.join("strace.log");

    let status = Command::new("strace")
        .args(["-f", "-qq", "-e", "trace=open,openat,openat2", "-o"])
        .arg(&log)
        .arg(std::env::current_exe().expect("the test binary"))
        .args([
            "--ignored",
            "--exact",
            "codegen::v2::inputs::tests::probe_the_command_in_the_project_named_by_the_environment",
            "--test-threads=1",
        ])
        .env("AZ_CODEGEN_PROBE_PROJECT", &root)
        .output()
        .expect("strace starts the test binary");
    assert!(status.status.success(), "the probe failed:\n{}", String::from_utf8_lossy(&status.stdout));

    let output_dir = CodegenOptions::default().dir(&root);
    let trace = fs::read_to_string(&log).expect("the strace log");
    let mut opened: Vec<String> = trace
        .lines()
        .filter_map(opened_for_reading)
        .map(PathBuf::from)
        .filter(|path| path.starts_with(&root) && !path.starts_with(&output_dir))
        // the probe's own files: the log of strace and the list the child writes
        .filter(|path| !matches!(path.file_name().and_then(|n| n.to_str()), Some("strace.log" | "recorded.json")))
        .map(|path| path.strip_prefix(&root).expect("below the root").to_string_lossy().replace('\\', "/"))
        .collect();
    opened.sort();
    opened.dedup();

    let recorded: Vec<InputFile> =
        serde_json::from_str(&fs::read_to_string(root.join("recorded.json")).expect("the recorded list")).expect("JSON");
    let listed: Vec<String> = recorded.into_iter().map(|f| f.path).collect();
    assert_eq!(opened, listed, "the files the command opened are not the files it lists as inputs");
    assert_eq!(listed, ["api.json"]);
}
