//! The digest of a toolchain: what it is made of, what it does not depend on, and what is read again.

use std::time::{Duration, SystemTime};

use super::*;
use crate::scratch::Scratch;

const HOST: &str = "x86_64-unknown-linux-gnu";
const OTHER: &str = "aarch64-unknown-linux-gnu";

/// A folder for one test, below the target folder of the build.
fn folder(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tc-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    Scratch::new(fs::canonicalize(&path).unwrap())
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A sysroot that has the files of a toolchain, with a text that tells the sysroots apart when they are to differ.
fn sysroot(at: &Path, std: &str) {
    write(&at.join("bin/rustc"), "the compiler");
    write(&at.join("lib/librustc_driver-1.so"), "the compiler as a library");
    write(&at.join("lib/libstd-1.so"), "the standard library as a library");
    write(&at.join("lib/libunrelated.so"), "a library of another program");
    write(&at.join(format!("lib/rustlib/{HOST}/lib/libstd-1.rlib")), std);
    write(&at.join(format!("lib/rustlib/{HOST}/codegen-backends/librustc_codegen_llvm-1.so")), "the code generator");
    write(&at.join(format!("lib/rustlib/{OTHER}/lib/libstd-1.rlib")), "the standard library of another target");
    write(&at.join("share/doc/readme"), "the documents");
}

fn digest_of(memory: &Path, at: &Path, triples: &[&str]) -> String {
    digest(memory, at, triples).unwrap()
}

#[test]
fn the_digest_is_of_the_content_and_not_of_the_place_or_the_time() {
    let base = folder("place");
    let (a, b) = (base.join("one/deep/sysroot"), base.join("two"));
    sysroot(&a, "the standard library");
    sysroot(&b, "the standard library");
    // a file a minute newer is the same toolchain
    let later = SystemTime::now() + Duration::from_secs(3600);
    fs::File::options().write(true).open(b.join("bin/rustc")).unwrap().set_modified(later).unwrap();
    let id = digest_of(&base.join("m1"), &a, &[HOST]);
    assert_eq!(id, digest_of(&base.join("m2"), &b, &[HOST]));
    assert!(cache::valid_id(&id), "{id}");
    // asked again with the memory of the first time: the same
    assert_eq!(id, digest_of(&base.join("m1"), &a, &[HOST]));
}

#[test]
fn another_standard_library_or_another_compiler_is_another_toolchain() {
    let base = folder("code");
    let at = base.join("sysroot");
    sysroot(&at, "the standard library");
    let same = digest_of(&base.join("m"), &at, &[HOST]);
    for (file, text) in [
        (format!("lib/rustlib/{HOST}/lib/libstd-1.rlib"), "the standard library built with other flags"),
        ("bin/rustc".to_string(), "a compiler of a distribution"),
        ("lib/librustc_driver-1.so".to_string(), "another compiler as a library"),
        ("lib/libstd-1.so".to_string(), "another standard library as a library"),
        (format!("lib/rustlib/{HOST}/codegen-backends/librustc_codegen_llvm-1.so"), "another code generator"),
    ] {
        let was = fs::read_to_string(at.join(&file)).unwrap();
        write(&at.join(&file), text);
        assert_ne!(digest_of(&base.join("m"), &at, &[HOST]), same, "{file}");
        // and back: the same digest again
        write(&at.join(&file), &was);
        assert_eq!(digest_of(&base.join("m"), &at, &[HOST]), same, "{file} back");
    }
    // a file that no compile reads does not change the digest: another library of the folder, a document, the standard library of a target not asked for
    write(&at.join("lib/libunrelated.so"), "a new program's library");
    write(&at.join("share/doc/readme"), "other documents");
    write(&at.join(format!("lib/rustlib/{OTHER}/lib/libstd-1.rlib")), "another one");
    assert_eq!(digest_of(&base.join("m"), &at, &[HOST]), same);
    // asked for, it is part of the toolchain of that compile
    let with_target = digest_of(&base.join("m"), &at, &[HOST, OTHER]);
    assert_ne!(with_target, same);
    // another size: a file of the same size, written in the same clock tick, keeps its time and is not read again
    write(&at.join(format!("lib/rustlib/{OTHER}/lib/libstd-1.rlib")), "and yet another one");
    assert_ne!(digest_of(&base.join("m"), &at, &[HOST, OTHER]), with_target);
    // the order and a repeated name do not matter, a target that is a path or empty is no folder
    assert_eq!(digest_of(&base.join("m"), &at, &[HOST, OTHER, HOST]), digest_of(&base.join("m"), &at, &[HOST, OTHER]));
    assert_eq!(digest_of(&base.join("m"), &at, &[HOST, "../custom.json", "", "/abs/target.json"]), digest_of(&base.join("m"), &at, &[HOST]));
}

#[test]
fn a_file_is_read_again_only_when_its_size_or_its_time_changed() {
    let base = folder("memory");
    let at = base.join("sysroot");
    sysroot(&at, "the standard library");
    let memory = base.join("m");
    let first = digest_of(&memory, &at, &[HOST]);
    let tsv = fs::read_dir(memory.join("toolchains")).unwrap().next().unwrap().unwrap().path();
    let lines = fs::read_to_string(&tsv).unwrap();
    assert_eq!(lines.lines().count(), 5, "{lines}");
    assert!(lines.contains("lib/rustlib/x86_64-unknown-linux-gnu/lib/libstd-1.rlib"), "{lines}");
    // the same size and the same time: the file is not read, the memory is believed
    let std = at.join(format!("lib/rustlib/{HOST}/lib/libstd-1.rlib"));
    let time = fs::metadata(&std).unwrap().modified().unwrap();
    fs::write(&std, "The standard library").unwrap();
    fs::File::options().write(true).open(&std).unwrap().set_modified(time).unwrap();
    assert_eq!(digest_of(&memory, &at, &[HOST]), first);
    // another time: read again
    fs::File::options().write(true).open(&std).unwrap().set_modified(time + Duration::from_secs(5)).unwrap();
    assert_ne!(digest_of(&memory, &at, &[HOST]), first);
    // a memory with lines that are broken, or with a digest that is no id, is read again and mended
    fs::write(&tsv, "not a line\n1\t2\tnot-an-id!\tbin/rustc\n").unwrap();
    assert_ne!(digest_of(&memory, &at, &[HOST]), first);
    assert!(fs::read_to_string(&tsv).unwrap().contains("bin/rustc"));
    // a memory that cannot be written is no failure
    let blocked = base.join("blocked");
    write(&blocked, "a file where a folder should be");
    assert!(digest(&blocked, &at, &[HOST]).is_ok());
}

#[test]
fn a_folder_that_is_no_toolchain_is_said_and_not_digested() {
    let base = folder("none");
    let memory = base.join("m");
    assert!(digest(&memory, Path::new(""), &[HOST]).unwrap_err().contains("prints no folder"));
    let empty = base.join("empty");
    fs::create_dir_all(&empty).unwrap();
    assert!(digest(&memory, &empty, &[HOST]).unwrap_err().contains("holds no bin/rustc"));
    let missing = base.join("missing");
    assert!(digest(&memory, &missing, &[HOST]).unwrap_err().contains("holds no bin/rustc"));
}
