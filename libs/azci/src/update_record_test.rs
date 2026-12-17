//! The signed record of a program: its text, the files beside the program, and each refusal of the check.

use super::*;
use crate::scratch::Scratch;
use crate::cache_trust::Signing;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-update-record-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn program(file: &Path) -> Program {
    Program { file: file.to_path_buf(), sha384: "ab".repeat(48), bytes: 18_432_000, arch: "x86_64", os: "linux" }
}

fn signed(release: &Signing, text: &str) -> Vec<u8> {
    cache_trust::seal_pool_list(release.signing_keys(), text.as_bytes()).unwrap()
}

#[test]
fn the_text_of_a_record_is_five_lines_of_the_file() {
    let text = text_of(&program(Path::new("azci-x86_64-linux")));
    assert_eq!(text, format!("azlin-azci-program 1\nos linux\narch x86_64\nbytes 18432000\nsha384 {}\n", "ab".repeat(48)));
    let (record, signature) = files_of(Path::new("/srv/binaries/azci-x86_64-linux"));
    assert_eq!(record, Path::new("/srv/binaries/azci-x86_64-linux.release"));
    assert_eq!(signature, Path::new("/srv/binaries/azci-x86_64-linux.release.sig"));
}

#[test]
fn a_record_that_the_release_key_signed_for_this_file_verifies() {
    let release = Signing::generate().unwrap();
    let program = program(Path::new("azci"));
    let text = text_of(&program);
    assert_eq!(verify(text.as_bytes(), &signed(&release, &text), &release.verify_keys(), &program), Ok(()));
}

#[test]
fn a_record_that_another_key_signed_is_refused_with_the_key_named() {
    let (release, other) = (Signing::generate().unwrap(), Signing::generate().unwrap());
    let program = program(Path::new("azci"));
    let text = text_of(&program);
    let why = verify(text.as_bytes(), &signed(&other, &text), &release.verify_keys(), &program).unwrap_err();
    assert!(why.contains("program record is not signed by the release key"), "{why}");
    let why = verify(text.as_bytes(), b"", &release.verify_keys(), &program).unwrap_err();
    assert!(why.contains("program record"), "{why}");
}

#[test]
fn a_signed_record_of_another_file_is_refused_with_the_line_that_differs() {
    let release = Signing::generate().unwrap();
    let file = program(Path::new("azci"));
    for (what, other) in [
        ("sha384", Program { sha384: "cd".repeat(48), ..file.clone() }),
        ("bytes", Program { bytes: 7, ..file.clone() }),
        ("arch", Program { arch: "aarch64", ..file.clone() }),
        ("os", Program { os: "macos", ..file.clone() }),
    ] {
        let text = text_of(&other);
        let why = verify(text.as_bytes(), &signed(&release, &text), &release.verify_keys(), &file).unwrap_err();
        assert!(why.contains(&format!("the signed record says `{what} ")), "{what}: {why}");
    }
    // a record with a line more or a line less is another text than the one made from the file
    let longer = format!("{}extra 1\n", text_of(&file));
    let why = verify(longer.as_bytes(), &signed(&release, &longer), &release.verify_keys(), &file).unwrap_err();
    assert!(why.contains("another number of lines"), "{why}");
}

#[test]
fn a_text_of_another_kind_that_the_release_key_signed_is_refused_by_its_first_line() {
    let release = Signing::generate().unwrap();
    let file = program(Path::new("azci"));
    let tools = "azlin-tools-list 1\nnamespace azlin-tools\nserial 1\nissued 1\n";
    let why = verify(tools.as_bytes(), &signed(&release, tools), &release.verify_keys(), &file).unwrap_err();
    assert!(why.contains("first line of the program record is `azlin-tools-list 1`"), "{why}");
}

#[test]
fn a_program_goes_to_a_node_when_its_two_files_check_and_each_gap_names_its_file() {
    let dir = folder("check");
    let release = Signing::generate().unwrap();
    let file = dir.join("azci-x86_64-linux");
    fs::write(&file, b"the bytes of the program").unwrap();
    let program = program(&file);
    let (record, signature) = files_of(&file);
    let key = || Ok(release.verify_keys());
    // the record is missing, then its signature
    let why = check_with(&program, key()).unwrap_err();
    assert!(why.contains(&record.display().to_string()) && why.contains("signed record") && why.contains("is missing"), "{why}");
    let text = text_of(&program);
    fs::write(&record, &text).unwrap();
    let why = check_with(&program, key()).unwrap_err();
    assert!(why.contains(&signature.display().to_string()) && why.contains("is missing"), "{why}");
    // both files stand there
    fs::write(&signature, signed(&release, &text)).unwrap();
    assert_eq!(check_with(&program, key()), Ok(()));
    // a record or a signature that grew past its cap is refused whole
    fs::write(&record, "x".repeat(MOST_RECORD_BYTES + 1)).unwrap();
    assert!(check_with(&program, key()).unwrap_err().contains("at most 1024 bytes"));
    fs::write(&record, &text).unwrap();
    fs::write(&signature, vec![0u8; cache_trust::MOST_SIG_BYTES + 1]).unwrap();
    assert!(check_with(&program, key()).unwrap_err().contains("at most 32768 bytes"));
    fs::write(&signature, signed(&release, &text)).unwrap();
    // a folder where the signature belongs
    fs::write(&record, &text).unwrap();
    fs::remove_file(&signature).unwrap();
    fs::create_dir(&signature).unwrap();
    assert!(check_with(&program, key()).unwrap_err().contains("regular file"));
}

#[test]
fn a_build_that_holds_zero_release_keys_sends_zero_programs() {
    let dir = folder("zero-key");
    let file = dir.join("azci");
    fs::write(&file, b"x").unwrap();
    let program = program(&file);
    let why = check_with(&program, cache_trust::release_key_from(None)).unwrap_err();
    assert_eq!(why, "no release key in this build");
}
