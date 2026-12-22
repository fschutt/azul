use std::cell::Cell;

use super::*;
use crate::{
    fixtures::{keyset, keyset_v3, rng, Keyset},
    zip::{Method, Part},
};

const AUTHORED: &str = "format = 2\nmin_azproxy = \"0.2.0\"\n\n[site]\nname = \"Example Docs\"\nhosts = [\"docs.example.org\"]\nkind = \"static\"\n\n[[cache]]\nmatch = \"/assets/*\"\nttl = \"1y\"\nimmutable = true\n";

fn build(authored: &str) -> Build<'_> {
    Build { authored, version: 3, built_at: 1_797_400_000, until: None, generator: "azproxy 0.2.0", site_id: [0xa1; 16], program_version: "0.2.0" }
}

fn page(n: usize) -> Vec<u8> {
    format!("<html><body>{}</body></html>\n", "a page of text ".repeat(n)).into_bytes()
}

fn files() -> Vec<(String, Vec<u8>)> {
    vec![
        ("files/assets/app.js".to_string(), b"console.log('app');\n".repeat(200)),
        ("files/index.html".to_string(), page(40)),
        ("files/photo.bin".to_string(), (0..=255u8).cycle().take(5000).collect()),
    ]
}

fn make_with(authored: &str, keys: &Keyset, files: &[(String, Vec<u8>)], limits: &Limits) -> Result<(Vec<u8>, Written)> {
    let items: Vec<FileInput<'_>> = files.iter().map(|(name, bytes)| FileInput { name: name.clone(), content: bytes as &dyn Content, compress: Compress::Smallest }).collect();
    write(Vec::new(), &build(authored), &items, &keys.owner, limits, &mut rng())
}

fn make(keys: &Keyset) -> (Vec<u8>, Written) {
    make_with(AUTHORED, keys, &files(), &Limits::default()).unwrap()
}

fn options() -> OpenOptions {
    OpenOptions { limits: Limits::default(), program_version: "0.2.0".to_string(), publisher: None }
}

/// Writes the entries again in the order of `entries` with the given meta and sig bytes: the way to make a file that is well formed as a zip
/// and says something that `open` has to refuse.
fn rezip(bytes: &[u8], edit: impl FnOnce(&mut Vec<u8>, &mut Vec<u8>, &mut Vec<(String, Vec<u8>)>)) -> Vec<u8> {
    let limits = Limits::default();
    let index = zip::open(bytes, &limits).unwrap();
    let mut meta = zip::read_all(bytes, &index.entries[0], &limits).unwrap();
    let mut sig_bytes = zip::read_all(bytes, &index.entries[1], &limits).unwrap();
    let mut rest: Vec<(String, Vec<u8>)> = index.entries[2..].iter().map(|entry| (entry.name.clone(), zip::read_all(bytes, entry, &limits).unwrap())).collect();
    edit(&mut meta, &mut sig_bytes, &mut rest);
    let mut writer = ZipWriter::new(Vec::new(), &limits);
    writer.add(zip::META_ENTRY, &meta, Compress::Stored).unwrap();
    writer.add(zip::SIG_ENTRY, &sig_bytes, Compress::Stored).unwrap();
    for (name, data) in &rest {
        writer.add(name, data, Compress::Stored).unwrap();
    }
    writer.finish().unwrap().0
}

fn replace_in(meta: &mut Vec<u8>, from: &str, to: &str) {
    let text = String::from_utf8(meta.clone()).unwrap();
    assert!(text.contains(from), "{from} is not in sdt.toml");
    *meta = text.replacen(from, to, 1).into_bytes();
}

#[test]
fn a_file_is_written_and_opened_under_both_suites() {
    for keys in [keyset(), keyset_v3()] {
        let (bytes, written) = make(&keys);
        assert_eq!(written.size, bytes.len() as u64);
        assert_eq!(written.entries, 3);
        assert_eq!(written.publisher, keys.owner.publisher(), "the publisher id is the one of the owner key");
        let file = open(&bytes, &options()).unwrap();
        assert_eq!(file.build_id, written.build_id);
        assert_eq!(file.meta_bytes.len(), written.meta_bytes);
        assert_eq!(file.sig.publisher, keys.owner.publisher());
        assert_eq!(file.sig.suite, keys.owner.suite);
        assert_eq!(file.meta.site.name, "Example Docs");
        let generated = file.meta.generated.as_ref().unwrap();
        assert_eq!((generated.version, generated.built_at, generated.generator.as_str()), (3, 1_797_400_000, "azproxy 0.2.0"));
        assert_eq!(generated.site_id, "a1".repeat(16));
        let names: Vec<&str> = file.index.entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["sdt.toml", "sdt.sig", "files/assets/app.js", "files/index.html", "files/photo.bin"]);
        let mut seen = Vec::new();
        file.verify_all(&bytes, |entry, data| {
            seen.push((entry.name.clone(), data));
            Ok(())
        })
        .unwrap();
        let mut want = files();
        want.sort();
        assert_eq!(seen, want);
        let text = String::from_utf8(file.meta_bytes.clone()).unwrap();
        assert!(text.starts_with(AUTHORED), "the author's text is kept as it was written");
        assert!(text.contains(&format!("\n{MARKER}\n[build]\n")));
    }
}

#[test]
fn the_same_input_gives_the_same_bytes_in_any_order() {
    let keys = keyset_v3();
    let first = make(&keys).0;
    assert_eq!(first, make(&keys).0, "a build is repeatable");
    let mut reversed = files();
    reversed.reverse();
    let again = make_with(AUTHORED, &keys, &reversed, &Limits::default()).unwrap().0;
    assert_eq!(first, again, "the order the caller lists the files in does not matter");
}

#[test]
fn the_build_id_is_the_hash_of_the_exact_bytes_of_sdt_toml() {
    let keys = keyset_v3();
    let (bytes, written) = make(&keys);
    let file = open(&bytes, &options()).unwrap();
    assert_eq!(file.build_id, keys.owner.suite.digest(&[BUILD_ID_LABEL, &file.meta_bytes]));
    let mut changed = files();
    changed[1].1.push(b'!');
    let other = make_with(AUTHORED, &keys, &changed, &Limits::default()).unwrap().1;
    assert_ne!(other.build_id, written.build_id, "a changed file changes the digest list and with it the build id");
}

#[test]
fn small_text_is_deflated_and_incompressible_data_is_stored() {
    let (bytes, _) = make(&keyset_v3());
    let file = open(&bytes, &options()).unwrap();
    let by_name = |name: &str| file.index.find(name).unwrap().method;
    assert_eq!(by_name("files/assets/app.js"), Method::Deflate);
    assert_eq!(by_name("files/index.html"), Method::Deflate);
    let noise = make_with(AUTHORED, &keyset_v3(), &[("files/n.bin".to_string(), crate::fixtures::pseudo(4000, 9))], &Limits::default()).unwrap().0;
    assert_eq!(open(&noise, &options()).unwrap().index.find("files/n.bin").unwrap().method, Method::Stored);
}

#[test]
fn the_signature_is_checked_before_one_byte_of_toml_is_read() {
    let keys = keyset_v3();
    let owner = &keys.owner;
    let good_sig = sig::sign(b"the signed bytes\n", owner, &mut rng()).unwrap();
    let zip_of = |meta: &[u8], sig: &str| {
        let mut writer = ZipWriter::new(Vec::new(), &Limits::default());
        writer.add(zip::META_ENTRY, meta, Compress::Stored).unwrap();
        writer.add(zip::SIG_ENTRY, sig.as_bytes(), Compress::Stored).unwrap();
        writer.finish().unwrap().0
    };
    let garbage = b"this is [not toml at all\n";
    let unsigned = zip_of(garbage, &good_sig);
    assert_eq!(open(&unsigned, &options()).unwrap_err().code, "sdt-reject-signature", "the text is not TOML and the signature does not hold: the signature is the first answer");
    let signed_garbage = zip_of(garbage, &sig::sign(garbage, owner, &mut rng()).unwrap());
    assert_eq!(open(&signed_garbage, &options()).unwrap_err().code, "sdt-toml-syntax", "a signed text is read, and its syntax is refused with the line");
}

#[test]
fn an_edited_sdt_toml_is_refused_by_the_signature() {
    let (bytes, _) = make(&keyset_v3());
    let edited = rezip(&bytes, |meta, _, _| replace_in(meta, "Example Docs", "Example Docz"));
    assert_eq!(open(&edited, &options()).unwrap_err().code, "sdt-reject-signature");
    let edited = rezip(&bytes, |meta, _, _| replace_in(meta, "ttl = \"1y\"", "ttl = \"1d\""));
    assert_eq!(open(&edited, &options()).unwrap_err().code, "sdt-reject-signature");
}

#[test]
fn a_file_signed_by_another_publisher_than_the_pinned_one_is_refused() {
    let keys = keyset_v3();
    let (bytes, written) = make(&keys);
    let mut pinned = options();
    pinned.publisher = Some(written.publisher);
    assert!(open(&bytes, &pinned).is_ok());
    pinned.publisher = Some([7; DIGEST_BYTES]);
    let error = open(&bytes, &pinned).unwrap_err();
    assert_eq!(error.code, "sdt-reject-signer");
    assert!(error.detail.contains(&hex(&written.publisher)) && error.detail.contains(&hex(&[7; DIGEST_BYTES])), "{error}");
}

#[test]
fn the_writer_cannot_make_a_file_without_sdt_sig() {
    let mut writer = ZipWriter::new(Vec::new(), &Limits::default());
    writer.add(zip::META_ENTRY, b"format = 2\n", Compress::Stored).unwrap();
    assert_eq!(writer.add("files/index.html", b"x", Compress::Stored).unwrap_err().code, "sdt-zip-order", "sdt.sig is the second entry");
    assert_eq!(writer.finish().unwrap_err().code, "sdt-zip-order", "and a file ends with it at the latest");
}

#[test]
fn the_sign_table_must_name_the_suite_and_publisher_of_sdt_sig() {
    let keys = keyset();
    let (bytes, _) = make(&keys);
    let other_suite = rezip(&bytes, |meta, sig_bytes, _| {
        replace_in(meta, "suite = 1\n", "suite = 3\n");
        *sig_bytes = sig::sign(meta, &keys.owner, &mut rng()).unwrap().into_bytes();
    });
    let error = open(&other_suite, &options()).unwrap_err();
    assert_eq!(error.code, "sdt-reject-signer");
    assert!(error.detail.contains("another suite or publisher"), "{error}");
    let other_publisher = rezip(&bytes, |meta, sig_bytes, _| {
        let text = String::from_utf8(meta.clone()).unwrap();
        let at = text.find("publisher = \"").unwrap() + "publisher = \"".len();
        let mut edited = text.clone();
        edited.replace_range(at..at + 2, if &text[at..at + 2] == "00" { "11" } else { "00" });
        *meta = edited.into_bytes();
        *sig_bytes = sig::sign(meta, &keys.owner, &mut rng()).unwrap().into_bytes();
    });
    assert_eq!(open(&other_publisher, &options()).unwrap_err().code, "sdt-reject-signer");
}

#[test]
fn the_digest_list_and_the_entries_are_the_same_names_in_the_same_order() {
    let keys = keyset_v3();
    let (bytes, _) = make(&keys);
    let extra = rezip(&bytes, |_, _, rest| rest.push(("files/zzz.txt".to_string(), b"not listed".to_vec())));
    let error = open(&extra, &options()).unwrap_err();
    assert_eq!((error.code, error.detail.as_str()), ("sdt-reject-files", "the entry files/zzz.txt is in the file and [files] does not list it"));
    let missing_last = rezip(&bytes, |_, _, rest| {
        rest.pop();
    });
    let error = open(&missing_last, &options()).unwrap_err();
    assert_eq!(error.code, "sdt-reject-files");
    assert!(error.detail.contains("[files] lists files/photo.bin and the file has no such entry"), "{error}");
    let renamed = rezip(&bytes, |_, _, rest| rest[1].0 = "files/index2.html".to_string());
    let error = open(&renamed, &options()).unwrap_err();
    assert_eq!(error.code, "sdt-reject-files");
    assert!(error.detail.contains("[files] lists files/index.html where the file has the entry files/index2.html"), "{error}");
}

#[test]
fn a_changed_entry_opens_and_is_refused_when_it_is_read() {
    let keys = keyset_v3();
    let (bytes, _) = make(&keys);
    let changed = rezip(&bytes, |_, _, rest| rest[1].1.push(b'!'));
    let file = open(&changed, &options()).unwrap();
    let entry = file.index.find("files/index.html").unwrap().clone();
    let error = file.read_verified(&changed, &entry).unwrap_err();
    assert_eq!(error.code, "sdt-reject-digest");
    assert!(error.detail.contains("files/index.html"), "{error}");
    let untouched = file.index.find("files/photo.bin").unwrap().clone();
    assert_eq!(file.read_verified(&changed, &untouched).unwrap().len(), 5000);
    assert_eq!(file.verify_all(&changed, |_, _| Ok(())).unwrap_err().code, "sdt-reject-digest", "a loader that reads every file finds the changed one");
    let sig_entry = file.index.entries[1].clone();
    assert_eq!(file.read_verified(&changed, &sig_entry).unwrap_err().code, "sdt-reject-files", "sdt.sig is no listed file");
}

#[test]
fn a_variant_needs_its_original_and_is_stored() {
    let keys = keyset_v3();
    let mut with = files();
    with.push(("variants/gzip/index.html".to_string(), vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0]));
    let items = |list: &[(String, Vec<u8>)], how: Compress| -> Vec<(String, Vec<u8>, Compress)> { list.iter().map(|(name, bytes)| (name.clone(), bytes.clone(), if name.starts_with("variants/") { how } else { Compress::Smallest })).collect() };
    let run = |list: Vec<(String, Vec<u8>, Compress)>| {
        let inputs: Vec<FileInput<'_>> = list.iter().map(|(name, bytes, how)| FileInput { name: name.clone(), content: bytes as &dyn Content, compress: *how }).collect();
        write(Vec::new(), &build(AUTHORED), &inputs, &keys.owner, &Limits::default(), &mut rng()).map(|(bytes, _)| bytes)
    };
    let bytes = run(items(&with, Compress::Stored)).unwrap();
    let file = open(&bytes, &options()).unwrap();
    assert_eq!(file.index.entries.last().unwrap().part, Part::Variant(zip::Variant::Gzip));
    let orphan = run(items(&with[1..], Compress::Stored).into_iter().filter(|(name, _, _)| name != "files/index.html").collect()).unwrap();
    let error = open(&orphan, &options()).unwrap_err();
    assert_eq!(error.code, "sdt-reject-files");
    assert!(error.detail.contains("has no file files/index.html that it is a copy of"), "{error}");
    let deflated = run(items(&with, Compress::Deflate)).unwrap();
    let error = open(&deflated, &options()).unwrap_err();
    assert_eq!(error.code, "sdt-reject-files");
    assert!(error.detail.contains("is deflated and a variant is stored"), "{error}");
}

#[test]
fn min_azproxy_is_checked_against_the_version_of_this_program() {
    let (bytes, _) = make(&keyset_v3());
    let mut old = options();
    old.program_version = "0.1.9".to_string();
    let error = open(&bytes, &old).unwrap_err();
    assert_eq!(error.code, "sdt-toml-version");
    assert!(error.detail.contains("azproxy update"), "{error}");
}

#[test]
fn the_writer_refuses_what_the_reader_would_refuse() {
    let keys = keyset_v3();
    let run = |authored: &str, list: &[(String, Vec<u8>)]| make_with(authored, &keys, list, &Limits::default()).map(|(bytes, _)| bytes);
    let marker = format!("{AUTHORED}\n{MARKER}\n");
    assert_eq!(run(&marker, &files()).unwrap_err().code, "sdt-toml-table");
    assert_eq!(run(&format!("{AUTHORED}\n[build]\nversion = 1\n"), &files()).unwrap_err().code, "sdt-toml-table");
    assert_eq!(run("format = 2\n", &files()).unwrap_err().code, "sdt-toml-missing");
    assert_eq!(run(AUTHORED, &[("files/a.txt".to_string(), b"a".to_vec()), ("files/a.txt".to_string(), b"b".to_vec())]).unwrap_err().code, "sdt-zip-order");
    assert_eq!(run(AUTHORED, &[("files/Readme.txt".to_string(), b"a".to_vec()), ("files/readme.txt".to_string(), b"b".to_vec())]).unwrap_err().code, "sdt-zip-twin");
    assert_eq!(run(AUTHORED, &[("index.html".to_string(), b"a".to_vec())]).unwrap_err().code, "sdt-zip-name", "a name outside files/ and variants/ is no entry");
    assert!(run(AUTHORED, &[]).is_ok(), "a site without files is written; the packager asks for an index");
}

#[test]
fn a_file_that_changes_while_it_is_packed_is_refused() {
    struct Moving {
        reads: Cell<u32>,
    }
    impl Content for Moving {
        fn len(&self) -> Result<u64> {
            Ok(4)
        }
        fn read(&self) -> Result<Vec<u8>> {
            self.reads.set(self.reads.get() + 1);
            Ok(vec![b'a' + u8::try_from(self.reads.get()).unwrap(); 4])
        }
    }
    let moving = Moving { reads: Cell::new(0) };
    let items = [FileInput { name: "files/live.log".to_string(), content: &moving, compress: Compress::Stored }];
    let error = write(Vec::new(), &build(AUTHORED), &items, &keyset_v3().owner, &Limits::default(), &mut rng()).unwrap_err();
    assert_eq!(error.code, "sdt-input-changed");
    assert!(error.detail.contains("files/live.log changed while it was packed"), "{error}");
}

#[test]
fn the_caps_of_the_zip_layer_name_their_setting() {
    let keys = keyset_v3();
    let small = Limits { meta_bytes: 100, ..Limits::default() };
    let error = make_with(AUTHORED, &keys, &files(), &small).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("--limit meta-bytes="), "{error}");
    let few = Limits { entries: 2, ..Limits::default() };
    let (bytes, _) = make(&keys);
    let error = open(&bytes, &OpenOptions { limits: few, ..options() }).unwrap_err();
    assert_eq!(error.code, "sdt-too-large");
    assert!(error.detail.contains("--limit entries="), "{error}");
}

#[test]
fn digests_and_quoted_names_have_one_form() {
    let digest = digest_of(Suite::V3, b"abc");
    assert!(digest.starts_with("sha256-") && digest.len() == 7 + 64 && digest[7..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{digest}");
    assert_ne!(digest, digest_of(Suite::V3, b"abd"));
    assert_eq!(quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    let table = crate::tomlite::parse(&format!("{} = {}\n", quote("files/a b\"c.html"), quote("x\\y"))).unwrap();
    assert_eq!(table.entries[0].key, "files/a b\"c.html");
    assert_eq!(table.entries[0].value, crate::tomlite::Value::Str("x\\y".to_string()));
}

#[test]
fn an_end_that_is_signed_in_is_read_back_and_an_end_before_the_build_is_refused() {
    let keys = keyset();
    let body = b"<h1>x</h1>".to_vec();
    let items = vec![FileInput { name: "files/index.html".to_string(), content: &body as &dyn Content, compress: Compress::Stored }];
    let ended = Build { until: Some(1_799_992_000), ..build(AUTHORED) };
    let (bytes, _) = write(Vec::new(), &ended, &items, &keys.owner, &Limits::default(), &mut rng()).unwrap();
    let opened = open(&bytes, &options()).unwrap();
    let generated = opened.meta.generated.unwrap();
    assert_eq!((generated.built_at, generated.valid_until), (1_797_400_000, Some(1_799_992_000)));
    let text = String::from_utf8(zip::read_all(&bytes, &zip::open(&bytes, &Limits::default()).unwrap().entries[0], &Limits::default()).unwrap()).unwrap();
    assert!(text.contains("built_at = 1797400000\nuntil = 1799992000\n"), "the end is in the signed text, after the time of the build:\n{text}");
    let (plain, _) = make(&keys);
    let plain_text = String::from_utf8(zip::read_all(&plain, &zip::open(&plain, &Limits::default()).unwrap().entries[0], &Limits::default()).unwrap()).unwrap();
    assert!(!plain_text.contains("until"), "{plain_text}");
    assert_eq!(open(&plain, &options()).unwrap().meta.generated.unwrap().valid_until, None);
    for end in [1_797_400_000u64, 1_000] {
        let early = Build { until: Some(end), ..build(AUTHORED) };
        let (bytes, _) = write(Vec::new(), &early, &items, &keys.owner, &Limits::default(), &mut rng()).unwrap();
        let error = open(&bytes, &options()).unwrap_err();
        assert_eq!(error.code, "sdt-toml-value", "{end}: {error}");
        assert!(error.detail.contains("until"), "{error}");
    }
}

#[test]
fn a_compressed_copy_of_something_else_is_found() {
    let keys = keyset_v3();
    let check = |copy: Vec<u8>| {
        let mut with = files();
        with.push(("variants/gzip/index.html".to_string(), copy));
        let inputs: Vec<FileInput<'_>> = with.iter().map(|(name, bytes)| FileInput { name: name.clone(), content: bytes as &dyn Content, compress: if name.starts_with("variants/") { Compress::Stored } else { Compress::Smallest } }).collect();
        let bytes = write(Vec::new(), &build(AUTHORED), &inputs, &keys.owner, &Limits::default(), &mut rng()).unwrap().0;
        let file = open(&bytes, &options()).unwrap();
        file.verify_all(&bytes, |_, _| Ok(())).expect("every entry is what was signed");
        file.verify_copies(&bytes).map_err(|error| error.code)
    };
    let gzip = |text: &[u8]| crate::pack::gzip_bytes(text).unwrap();
    assert_eq!(check(gzip(&page(40))), Ok(()));
    assert_eq!(check(gzip(b"<h1>another page</h1>")), Err("sdt-variant-differs"));
    // one more part behind the file, which some browsers read on
    assert_eq!(check([gzip(&page(40)), gzip(b"<script>more</script>")].concat()), Err("sdt-variant-differs"));
    // the file in two parts: some browsers show the first one only
    let whole = page(40);
    assert_eq!(check([gzip(&whole[..100]), gzip(&whole[100..])].concat()), Err("sdt-variant-differs"));
    // a small copy that would grow without end stops behind the size of the file
    assert_eq!(check(gzip(&vec![b'a'; 20_000_000])), Err("sdt-variant-differs"));
    assert!(check(vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0]).is_err());
}
