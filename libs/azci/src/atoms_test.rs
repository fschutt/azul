use std::{io::Cursor, path::PathBuf};

use azul_crypto::compat::sha256;

use super::*;
use crate::scratch::Scratch;

/// The package that `wasmer package build` (7.6.0) made of two small modules, `first` and `second`: `testdata/two-atoms.webc`.
/// The numbers are what python3's hashlib says of the two modules.
pub(crate) const FIRST_KEY: &str = "CAAF1CAE44605158629F9F7F4DD35641CB0EF088BB790C513F7355449BB9C6B9";
pub(crate) const SECOND_KEY: &str = "3B5ABA13939EFD184200B22A624BA93969239B09C8DA7FFCF1D964BF4D77933D";
pub(crate) const FIRST_SHA384: &str = "sha384:d34afa6bd1c534b5a667a72c123b24479165a6f008264501e794683098bf11bdfcb4e6e717b6085fa332c8ef30716c5f";
pub(crate) const SECOND_SHA384: &str = "sha384:bef52a314fdbdb39f54eb2687e56ec69ee9c88b74e8fe833b007fe8466c8e5c1e8a62aec17f3ca7f7b1fe2ede89c4bcd";

pub(crate) fn two_atoms() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata").join("two-atoms.webc")
}

/// A module of WebAssembly with a custom section that says `note`, as the two files that the package was built from.
fn module(note: &[u8]) -> Vec<u8> {
    let mut bytes = b"\0asm\x01\0\0\0".to_vec();
    bytes.extend([0, u8::try_from(1 + 4 + note.len()).unwrap(), 4]);
    bytes.extend(b"azci");
    bytes.extend(note);
    bytes
}

fn first_bytes() -> Vec<u8> {
    module(b"first atom of the fixture")
}

fn second_bytes() -> Vec<u8> {
    module(b"second atom of the fixture, a little longer")
}

fn encode64(bytes: &[u8]) -> String {
    static DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0u32, |word, (at, byte)| word | (u32::from(*byte) << (16 - 8 * at)));
        for at in 0..4 {
            if at <= chunk.len() {
                text.push(char::from(DIGITS[((word >> (18 - 6 * at)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

fn signature(bytes: &[u8]) -> String {
    format!("sha256:{}", encode64(&sha256(bytes)))
}

/// CBOR: the head of an item.
fn head(out: &mut Vec<u8>, major: u8, value: u64) {
    let major = major << 5;
    match value {
        0..=23 => out.push(major | u8::try_from(value).unwrap()),
        24..=255 => out.extend([major | 24, u8::try_from(value).unwrap()]),
        256..=65535 => {
            out.push(major | 25);
            out.extend(u16::try_from(value).unwrap().to_be_bytes());
        }
        _ => {
            out.push(major | 26);
            out.extend(u32::try_from(value).unwrap().to_be_bytes());
        }
    }
}

fn text(out: &mut Vec<u8>, text: &str) {
    head(out, 3, text.len() as u64);
    out.extend(text.as_bytes());
}

/// A map of 13 pairs with every kind of item that `skip` passes over: numbers of every width, bytes, text, a list and a map of
/// fixed length and of no fixed length, text and bytes in pieces, a tag, booleans, null and floats of 16, 32 and 64 bits.
fn noise() -> Vec<u8> {
    let mut out = Vec::new();
    head(&mut out, 5, 13);
    let pairs: [(&str, Vec<u8>); 13] = [
        ("small", vec![0x05]),
        ("negative", vec![0x38, 0x63]),
        ("wide", vec![0x1B, 0, 0, 0, 1, 0, 0, 0, 0]),
        ("bytes", vec![0x42, 1, 2]),
        ("text in pieces", vec![0x7F, 0x62, b'a', b'b', 0x62, b'c', b'd', 0xFF]),
        ("bytes in pieces", vec![0x5F, 0x41, 1, 0x41, 2, 0xFF]),
        ("list", vec![0x83, 1, 2, 3]),
        ("open list", vec![0x9F, 1, 0x80, 0xA0, 0xFF]),
        ("open map", vec![0xBF, 0x61, b'k', 0x61, b'v', 0xFF]),
        ("tag", vec![0xD8, 32, 0x63, b'u', b'r', b'l']),
        ("booleans", vec![0x82, 0xF5, 0xF4]),
        ("null", vec![0xF6]),
        ("floats", vec![0x83, 0xF9, 0x3C, 0x00, 0xFA, 0x3F, 0x80, 0, 0, 0xFB, 0x3F, 0xF0, 0, 0, 0, 0, 0, 0]),
    ];
    for (key, value) in pairs {
        text(&mut out, key);
        out.extend(value);
    }
    out
}

/// What the manifest of a test says of an atom. A field that is `None` is not written.
struct Said<'a> {
    name: &'a str,
    kind: Option<&'a str>,
    signature: Option<String>,
}

/// The manifest as CBOR: the atoms between other things that are passed over. `open` writes the maps with no fixed length.
fn manifest(atoms: &[Said], open: bool) -> Vec<u8> {
    let mut out = Vec::new();
    head(&mut out, 5, 3);
    text(&mut out, "package");
    out.extend(noise());
    text(&mut out, "atoms");
    if open {
        out.push(0xBF);
    } else {
        head(&mut out, 5, atoms.len() as u64);
    }
    for atom in atoms {
        text(&mut out, atom.name);
        if open {
            out.push(0xBF);
        } else {
            head(&mut out, 5, 1 + u64::from(atom.kind.is_some()) + u64::from(atom.signature.is_some()));
        }
        if let Some(kind) = atom.kind {
            text(&mut out, "kind");
            text(&mut out, kind);
        }
        text(&mut out, "annotations");
        out.extend(noise());
        if let Some(signature) = &atom.signature {
            text(&mut out, "signature");
            text(&mut out, signature);
        }
        if open {
            out.push(0xFF);
        }
    }
    if open {
        out.push(0xFF);
    }
    text(&mut out, "commands");
    out.extend(noise());
    out
}

/// The header and the bytes of the volume of the atoms: a directory with a file for each of `files`, with the name, the bytes and
/// the sha256 that the header gives.
fn volume(files: &[(&str, Vec<u8>, [u8; 32])]) -> Vec<u8> {
    let entries: usize = files.iter().map(|(name, ..)| 48 + name.len()).sum();
    let rest = 24 + 32 + entries;
    // the entries of the files follow the directory, 73 bytes each
    let base = 9 + rest;
    let mut header = vec![30];
    header.extend((rest as u64).to_le_bytes());
    header.extend([0u8; 24 + 32]);
    for (at, (name, ..)) in files.iter().enumerate() {
        header.extend(((base + 73 * at) as u64).to_le_bytes());
        header.extend([0u8; 32]);
        header.extend((name.len() as u64).to_le_bytes());
        header.extend(name.as_bytes());
    }
    let mut data: Vec<u8> = Vec::new();
    for (_, bytes, sha) in files {
        header.push(31);
        header.extend((data.len() as u64).to_le_bytes());
        header.extend(((data.len() + bytes.len()) as u64).to_le_bytes());
        header.extend(sha);
        header.extend([0u8; 24]);
        data.extend(bytes);
    }
    let mut out = Vec::new();
    out.extend((header.len() as u64).to_le_bytes());
    out.extend(header);
    out.extend((data.len() as u64).to_le_bytes());
    out.extend(data);
    out
}

/// A section that is not the index: the tag, the sha256 of the data, the length and the data.
fn section(out: &mut Vec<u8>, tag: u8, data: &[u8]) {
    out.push(tag);
    out.extend(sha256(data));
    out.extend((data.len() as u64).to_le_bytes());
    out.extend(data);
}

/// A package of version 3 with this manifest and this volume of atoms.
fn webc(manifest: &[u8], volume: &[u8]) -> Vec<u8> {
    let mut out = b"\0webc003".to_vec();
    // the index: what it holds is not read
    out.push(INDEX);
    out.extend(16u64.to_le_bytes());
    out.extend([0u8; 16]);
    section(&mut out, MANIFEST, manifest);
    section(&mut out, ATOMS, volume);
    out
}

/// A package of these modules, each listed in the manifest with the signature that is the sha256 of its bytes.
pub(crate) fn package_of(modules: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let said: Vec<Said> = modules.iter().map(|(name, bytes)| Said { name, kind: Some(WASM_KIND), signature: Some(signature(bytes)) }).collect();
    let files: Vec<_> = modules.iter().map(|(name, bytes)| (*name, bytes.clone(), sha256(bytes))).collect();
    webc(&manifest(&said, false), &volume(&files))
}

fn read_bytes(bytes: Vec<u8>) -> Result<Package, String> {
    let length = bytes.len() as u64;
    read(&mut Cursor::new(bytes), length)
}

fn folder(name: &str) -> Scratch {
    Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-atoms-{name}-{}", std::process::id())))
}

#[test]
fn the_modules_of_the_fixture_are_the_files_that_wasmer_was_given() {
    assert_eq!(first_bytes().len(), 40);
    assert_eq!(second_bytes().len(), 58);
    assert_eq!(upper_hex(&sha256(&first_bytes())), FIRST_KEY);
    assert_eq!(upper_hex(&sha256(&second_bytes())), SECOND_KEY);
    assert_eq!(replicate::sha384(|sink| sink.write_all(&first_bytes()).map_err(|e| e.to_string())).unwrap(), FIRST_SHA384);
    assert_eq!(replicate::sha384(|sink| sink.write_all(&second_bytes()).map_err(|e| e.to_string())).unwrap(), SECOND_SHA384);
}

#[test]
fn the_atoms_of_a_package_that_wasmer_built_are_read_with_their_keys_and_digests() {
    let package = read_file(&two_atoms()).unwrap();
    assert!(package.left_out.is_empty(), "{:?}", package.left_out);
    let found: Vec<_> = package.atoms.iter().map(|atom| (atom.name.as_str(), atom.key.as_str(), atom.digest.as_str(), atom.size)).collect();
    assert_eq!(found, [("first", FIRST_KEY, FIRST_SHA384, 40), ("second", SECOND_KEY, SECOND_SHA384, 58)]);
}

#[test]
fn the_atoms_of_a_package_made_by_the_test_are_read_the_same_way() {
    let modules = [("first", first_bytes()), ("second", second_bytes())];
    let found = read_bytes(package_of(&modules)).unwrap();
    assert_eq!(found, read_file(&two_atoms()).unwrap());
}

#[test]
fn the_key_of_a_signature_is_the_base64_of_its_sha256_in_upper_case() {
    // the atom of the bash package of the store (read from its manifest)
    let key = key_of("sha256:Wzep+V/KUPVQJLf8N7eG+oACTlUyAmbLGZNnKdJMcM4=").unwrap();
    assert_eq!(key, "5B37A9F95FCA50F55024B7FC37B786FA80024E55320266CB19936729D24C70CE");
    assert_eq!(key_of("sha256:Wzep+V/KUPVQJLf8N7eG+oACTlUyAmbLGZNnKdJMcM4").unwrap(), key, "the padding is not needed");
    for (wrong, what) in [
        ("sha384:Wzep+V/KUPVQJLf8N7eG+oACTlUyAmbLGZNnKdJMcM4=", "not a sha256"),
        ("Wzep+V/KUPVQJLf8N7eG+oACTlUyAmbLGZNnKdJMcM4=", "not a sha256"),
        ("sha256:Wzep-V_KUPVQJLf8N7eG-oACTlUyAmbLGZNnKdJMcM4=", "not base64"),
        ("sha256:AAAA", "not 32 bytes"),
    ] {
        let why = key_of(wrong).unwrap_err();
        assert!(why.contains(what), "{wrong}: {why}");
    }
}

#[test]
fn base64_text_is_decoded_with_and_without_padding_and_nothing_else() {
    assert_eq!(base64("").unwrap(), b"");
    assert_eq!(base64("Zg==").unwrap(), b"f");
    assert_eq!(base64("Zm8=").unwrap(), b"fo");
    assert_eq!(base64("Zm9v").unwrap(), b"foo");
    assert_eq!(base64("Zm9vYg").unwrap(), b"foob");
    assert_eq!(base64("Zm9vYmE=").unwrap(), b"fooba");
    assert!(base64("Zm9*").is_none());
    assert!(base64("Zm9v YmE").is_none());
    assert_eq!(encode64(b"fooba"), "Zm9vYmE=");
}

#[test]
fn a_manifest_with_every_kind_of_item_is_read_in_both_forms_of_its_maps() {
    let modules = [("first", first_bytes()), ("second", second_bytes())];
    let said: Vec<Said> = modules.iter().map(|(name, bytes)| Said { name, kind: Some(WASM_KIND), signature: Some(signature(bytes)) }).collect();
    let files: Vec<_> = modules.iter().map(|(name, bytes)| (*name, bytes.clone(), sha256(bytes))).collect();
    for open in [false, true] {
        let found = read_bytes(webc(&manifest(&said, open), &volume(&files))).unwrap();
        assert_eq!(found.atoms.len(), 2, "open {open}");
        assert!(found.left_out.is_empty(), "open {open}: {:?}", found.left_out);
    }
}

#[test]
fn an_atom_that_the_manifest_does_not_agree_with_is_left_out_and_said() {
    let (first, second) = (first_bytes(), second_bytes());
    let right = |name: &'static str, bytes: &[u8]| Said { name, kind: Some(WASM_KIND), signature: Some(signature(bytes)) };
    let not_wasm = b"this is text and not a module".to_vec();
    let said = vec![
        right("fine", &first),
        // a signature of other bytes
        right("changed", &second),
        // no word of it in the manifest: "unlisted" is in the volume only
        // not wasm for the manifest: nothing is said of it
        Said { name: "script", kind: Some("https://webc.org/kind/something-else"), signature: Some(signature(&not_wasm)) },
        Said { name: "nokind", kind: None, signature: Some(signature(&first)) },
        Said { name: "nosignature", kind: Some(WASM_KIND), signature: None },
        Said { name: "sha384", kind: Some(WASM_KIND), signature: Some("sha384:AAAA".to_string()) },
        right("text", &not_wasm),
    ];
    let files = vec![
        ("fine", first.clone(), sha256(&first)),
        ("changed", first.clone(), sha256(&first)),
        ("unlisted", first.clone(), sha256(&first)),
        ("script", not_wasm.clone(), sha256(&not_wasm)),
        ("nokind", first.clone(), sha256(&first)),
        ("nosignature", first.clone(), sha256(&first)),
        ("sha384", first.clone(), sha256(&first)),
        ("text", not_wasm.clone(), sha256(&not_wasm)),
        ("bad name", first.clone(), sha256(&first)),
    ];
    let found = read_bytes(webc(&manifest(&said, false), &volume(&files))).unwrap();
    let names: Vec<_> = found.atoms.iter().map(|atom| atom.name.as_str()).collect();
    assert_eq!(names, ["fine"]);
    let why = |name: &str| found.left_out.iter().find(|(there, _)| there == name).map(|(_, why)| why.as_str());
    assert_eq!(why("changed"), Some("the manifest names another sha256 than the file has: no compiled module is looked up"));
    assert_eq!(why("unlisted"), Some("the manifest of the package does not list the atom: no compiled module is looked up"));
    assert_eq!(why("nokind"), Some("the manifest does not say what kind of atom it is: no compiled module is looked up"));
    assert_eq!(why("nosignature"), Some("the manifest gives no signature: no compiled module is looked up"));
    assert_eq!(why("sha384"), Some("the signature in the manifest is not a sha256: no compiled module is looked up"));
    assert_eq!(why("text"), Some("the atom is not a module of WebAssembly: no compiled module is looked up"));
    assert_eq!(why(""), Some("an atom has a name that is not a plain file name: no compiled module is looked up for it"));
    assert_eq!(why("script"), None, "an atom that is not a module is not said");
    assert_eq!(found.left_out.len(), 7, "{:?}", found.left_out);
}

#[test]
fn a_file_that_is_not_a_package_of_version_3_is_said_and_no_error_for_the_job() {
    let good = fs::read(two_atoms()).unwrap();
    let says = |bytes: Vec<u8>| read_bytes(bytes).unwrap_err();
    assert_eq!(says(b"abc".to_vec()), "the file is too short to be a package");
    assert_eq!(says(b"this is not a package at all".to_vec()), "the file is not a package (webc)");
    let mut other = good.clone();
    other[7] = b'2';
    assert_eq!(says(other), "the package is of version 002, and only version 3 is read");
    let mut odd = good.clone();
    odd[5] = 0xFF;
    assert_eq!(says(odd), "the package is of a version that is not read");
    assert_eq!(says(good[..100].to_vec()), "a section reaches past the end of the file: the file is cut off");
    // the file ends in the middle of the head of a section
    assert_eq!(says(good[..good.len() - 1].to_vec()), "a section reaches past the end of the file: the file is cut off");
    let mut stub = b"\0webc003".to_vec();
    stub.extend([INDEX, 0, 0]);
    assert!(says(stub).starts_with("the file is cut off: "));
    // no manifest, no atoms
    let mut bare = b"\0webc003".to_vec();
    bare.push(INDEX);
    bare.extend(0u64.to_le_bytes());
    assert_eq!(says(bare.clone()), "the package has no manifest");
    section(&mut bare, MANIFEST, &manifest(&[], false));
    assert_eq!(says(bare), "the package has no atoms");
}

#[test]
fn a_package_that_goes_over_a_limit_is_said_and_not_read() {
    let modules = [("first", first_bytes())];
    let good = package_of(&modules);
    // a manifest of more than 4 MiB
    let mut big = b"\0webc003".to_vec();
    big.push(INDEX);
    big.extend(0u64.to_le_bytes());
    section(&mut big, MANIFEST, &vec![0u8; (LARGEST_MANIFEST + 1) as usize]);
    section(&mut big, ATOMS, &volume(&[]));
    assert_eq!(read_bytes(big).unwrap_err(), "the manifest is larger than 4 MiB");
    // a header of the atoms of more than 1 MiB
    let mut header = b"\0webc003".to_vec();
    header.push(INDEX);
    header.extend(0u64.to_le_bytes());
    section(&mut header, MANIFEST, &manifest(&[], false));
    let mut data = (2u64 << 20).to_le_bytes().to_vec();
    data.extend([0u8; 8]);
    section(&mut header, ATOMS, &data);
    assert!(read_bytes(header).unwrap_err().starts_with("the header of the atoms is 2097152 bytes"));
    // more than 256 atoms in the volume
    let wasm = b"\0asm".to_vec();
    let names: Vec<String> = (0..=MOST_ATOMS).map(|at| format!("a{at}")).collect();
    let files: Vec<_> = names.iter().map(|name| (name.as_str(), wasm.clone(), sha256(&wasm))).collect();
    let many = webc(&manifest(&[], false), &volume(&files));
    assert_eq!(read_bytes(many).unwrap_err(), "the package has more than 256 atoms");
    // more than 1024 atoms in the manifest
    let said: Vec<Said> = (0..=MOST_DECLARED).map(|_| Said { name: "x", kind: None, signature: None }).collect();
    let listed = webc(&manifest(&said, false), &volume(&[]));
    assert_eq!(read_bytes(listed).unwrap_err(), "the manifest lists more than 1024 atoms");
    // more than 64 sections
    let mut sections = good.clone();
    for _ in 0..MOST_SECTIONS {
        section(&mut sections, 4, b"a volume");
    }
    assert_eq!(read_bytes(sections).unwrap_err(), "the package has more than 64 sections");
    // a manifest that nests deeper than 32 levels
    let mut deep = Vec::new();
    head(&mut deep, 5, 1);
    text(&mut deep, "package");
    for _ in 0..40 {
        head(&mut deep, 4, 1);
    }
    deep.push(0);
    assert_eq!(read_bytes(webc(&deep, &volume(&[]))).unwrap_err(), "the manifest nests deeper than 32 levels");
}

#[test]
fn a_manifest_and_a_volume_that_do_not_hold_together_are_said() {
    // a manifest that is not a map
    let mut list = Vec::new();
    head(&mut list, 4, 0);
    assert_eq!(read_bytes(webc(&list, &volume(&[]))).unwrap_err(), "the manifest is not a map");
    // an item that CBOR does not have
    assert!(read_bytes(webc(&[0x1C], &volume(&[]))).unwrap_err().starts_with("the manifest has an item of an unknown kind"));
    // a manifest that ends in the middle of an item
    assert!(read_bytes(webc(&[0xA1, 0x65, b'a', b't'], &volume(&[]))).unwrap_err().starts_with("the data ends too soon: "));
    // a directory that is not one
    let mut not_a_directory = volume(&[]);
    not_a_directory[8] = 7;
    assert_eq!(read_bytes(webc(&manifest(&[], false), &not_a_directory)).unwrap_err(), "the atoms are not in a directory");
    // a file of the volume that reaches past the bytes of the volume
    let first = first_bytes();
    let said = [Said { name: "first", kind: Some(WASM_KIND), signature: Some(signature(&first)) }];
    let mut short = volume(&[("first", first.clone(), sha256(&first))]);
    let end = short.len();
    // the length of the bytes of the volume is the u64 before them: it says 4 and the file entry says 40
    short[end - first.len() - 8..end - first.len()].copy_from_slice(&4u64.to_le_bytes());
    let found = read_bytes(webc(&manifest(&said, false), &short)).unwrap();
    assert!(found.atoms.is_empty());
    assert_eq!(found.left_out, [("first".to_string(), "the atom does not stand inside the bytes of the volume: no compiled module is looked up".to_string())]);
}

#[test]
fn the_atoms_are_kept_next_to_the_file_and_read_back_from_there() {
    let root = folder("kept");
    let store = Store { root: root.join("home") };
    let used = Used { name: "pair".to_string(), digest: replicate::sha384_of(&two_atoms()).unwrap(), package: true };
    let blob = tool_use::blob(&store, &used);
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::copy(two_atoms(), &blob).unwrap();
    let first = of(&store, &used).unwrap();
    assert_eq!(first.atoms.len(), 2);
    let kept = store.root.join("tools").join("atoms").join(used.file_name());
    let text = fs::read_to_string(&kept).unwrap();
    assert!(text.starts_with("azci-atoms 1\natom first CAAF1CAE"), "{text}");
    // no temporary file is left
    assert_eq!(fs::read_dir(kept.parent().unwrap()).unwrap().count(), 1);
    // the answer is the kept one: the file is not read a second time
    fs::write(&blob, b"not a package any more").unwrap();
    assert_eq!(of(&store, &used).unwrap(), first);
    // a kept answer that is not exactly what was written is made again, and then the file is read and said not to be a package
    fs::write(&kept, text.replace("atom first", "atom First!")).unwrap();
    assert_eq!(of(&store, &used).unwrap_err(), "the file is not a package (webc)");
    fs::copy(two_atoms(), &blob).unwrap();
    assert_eq!(of(&store, &used).unwrap(), first);
    assert_eq!(fs::read_to_string(&kept).unwrap(), text);
}

#[test]
fn the_kept_text_is_read_back_exactly_and_nothing_else_is_taken() {
    let package = Package {
        atoms: vec![Atom { name: "first".to_string(), key: FIRST_KEY.to_string(), digest: FIRST_SHA384.to_string(), size: 40 }],
        left_out: vec![
            ("changed".to_string(), "the manifest names another sha256 than the file has: no compiled module is looked up".to_string()),
            (String::new(), "an atom has a name that is not a plain file name: no compiled module is looked up for it".to_string()),
        ],
    };
    assert_eq!(Package::from_text(&package.to_text()), Some(package.clone()));
    let text = package.to_text();
    let atom = text.lines().nth(1).unwrap().to_string();
    for wrong in [
        text.replace("azci-atoms 1", "azci-atoms 2"),
        text.replace(FIRST_KEY, &FIRST_KEY.to_ascii_lowercase()),
        text.replace("sha384:d34a", "sha384:D34A"),
        text.replace(&atom, &format!("{atom} extra")),
        text.replace(" 40\n", " forty\n"),
        text.replace("atom first", "atom .first"),
        text.replace("left changed", "left chan!ged"),
        format!("{text}other line\n"),
        String::new(),
    ] {
        assert_eq!(Package::from_text(&wrong), None, "{wrong}");
    }
}
