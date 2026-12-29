//! Seeds: the three lock files read, keys made of the pins, the h1: hash of the go command, and the files of each ecosystem from a folder
//! into the cache folder and from there into the layouts of the tools, with every file checked against its pin on both ways.

use std::io::Write;

use super::*;
use crate::scratch::Scratch;

/// The zip of github.com/fatih/camelcase v1.0.0 as proxy.golang.org serves it (MIT licence, its LICENSE.md is in the zip).
const CAMELCASE_ZIP: &[u8] = include_bytes!("../testdata/gomod-camelcase-v1.0.0.zip");
const CAMELCASE_MOD: &[u8] = b"module github.com/fatih/camelcase\n";
const CAMELCASE_INFO: &[u8] = br#"{"Version":"v1.0.0","Time":"2017-10-27T10:42:57Z"}"#;
/// The two lines of go.sum for it, as `go mod download -json` names them.
const CAMELCASE_SUM: &str = "github.com/fatih/camelcase v1.0.0 h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=\ngithub.com/fatih/camelcase v1.0.0/go.mod h1:yN2Sb0lFhZJUdVvtELVWefmrXpuZESvPmqwoZc+/fpc=\n";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-seed-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(fs::canonicalize(&folder).unwrap())
}

fn chain_in(dir: &Path) -> ChainStore {
    ChainStore::new(LocalStore::open(dir, 1 << 30).unwrap(), Vec::new(), false)
}

fn put(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn integrity_of(data: &[u8]) -> String {
    format!("sha512-{}", base64_encode(&digest_of(HashAlg::Sha512, data)))
}

/// A zip with stored (`false`) and deflated (`true`) files, as the go command writes one.
fn zip_of(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data, deflate) in files {
        let packed = if *deflate {
            let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(data).unwrap();
            encoder.finish().unwrap()
        } else {
            data.to_vec()
        };
        let method: u16 = if *deflate { 8 } else { 0 };
        let offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&[0; 8]);
        central.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

// ---------------------------------------------------------------------------------------------------------------------------
// The lock files

#[test]
fn go_sum_gives_one_pin_per_zip_line_with_the_hash_of_its_go_mod_line() {
    let text = format!(
        "{CAMELCASE_SUM}golang.org/x/text v0.3.0/go.mod h1:NqM8EUOU14njkJ3fqMW+pc6Ldnwhi/IjpwHt7yyuwOQ=\n\nbroken line\ngithub.com/a/b v1.0.0 sha256:abc\n../evil v1.0.0 h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=\ngithub.com/BurntSushi/toml v1.2.0+incompatible h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=\n"
    );
    let parsed = parse_go_sum(&text);
    assert_eq!(parsed.pins.len(), 2, "{:?}", parsed.pins);
    let camel = parsed.pins.iter().find(|p| p.name == "github.com/fatih/camelcase").unwrap();
    assert_eq!(camel.version, "v1.0.0");
    assert_eq!(camel.digest, "h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=");
    assert_eq!(camel.extra, "h1:yN2Sb0lFhZJUdVvtELVWefmrXpuZESvPmqwoZc+/fpc=");
    let toml = parsed.pins.iter().find(|p| p.name == "github.com/BurntSushi/toml").unwrap();
    assert_eq!((toml.version.as_str(), toml.extra.as_str()), ("v1.2.0+incompatible", ""));
    // a /go.mod line alone is no pin; the broken lines are named
    assert!(!parsed.pins.iter().any(|p| p.name == "golang.org/x/text"));
    assert_eq!(parsed.notes.len(), 3, "{:?}", parsed.notes);
    assert!(parsed.notes.iter().any(|n| n.contains("three words")));
    assert!(parsed.notes.iter().any(|n| n.contains("no h1: hash")));
    assert!(parsed.notes.iter().any(|n| n.contains("line 7: a module path")));
}

#[test]
fn requirements_join_continuations_and_give_one_pin_per_hash() {
    let a = "a".repeat(64);
    let b = "B".repeat(64);
    let c = "c".repeat(64);
    let text = format!(
        "# a comment\n--index-url https://pypi.org/simple\n-r other.txt\nFoo_Bar[extra]==1.0 \\\n    --hash=sha256:{a} \\\n    --hash=sha256:{b}  # two files\nzope.interface==5.4.0 ; python_version >= \"3.8\" --hash sha256:{c}\nunpinned>=2.0 --hash=sha256:{a}\nnohash==1.0\nweak==1.0 --hash=md5:abc\n"
    );
    let parsed = parse_requirements(&text);
    let pins: Vec<(&str, &str, &str)> = parsed.pins.iter().map(|p| (p.name.as_str(), p.version.as_str(), p.digest.as_str())).collect();
    let lower_b = b.to_ascii_lowercase();
    assert_eq!(pins, vec![("foo-bar", "1.0", a.as_str()), ("foo-bar", "1.0", lower_b.as_str()), ("zope-interface", "5.4.0", c.as_str())]);
    assert!(parsed.notes.iter().any(|n| n.contains("line 8: the version is named with a sign other than ==")), "{:?}", parsed.notes);
    assert!(parsed.notes.iter().any(|n| n.contains("nohash==1.0 has no --hash")), "{:?}", parsed.notes);
    assert!(parsed.notes.iter().any(|n| n.contains("line 10: a hash that is no sha256 pin")), "{:?}", parsed.notes);
    assert_eq!(normalize_project("Zope.Interface__x"), "zope-interface-x");
}

#[test]
fn package_lock_reads_the_packages_map_with_scoped_nested_and_aliased_names() {
    let abc = "sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";
    let text = serde_json::json!({
        "lockfileVersion": 3,
        "packages": {
            "": {"name": "root", "version": "1.0.0"},
            "node_modules/@scope/pkg": {"version": "1.0.0", "resolved": "https://registry.npmjs.org/@scope/pkg/-/pkg-1.0.0.tgz", "integrity": abc},
            "node_modules/a/node_modules/b": {"version": "2.0.0", "resolved": "https://registry.npmjs.org/b/-/b-2.0.0.tgz", "integrity": format!("sha1-qUqqqqqqqqqqqqqqqqqqqqqqqqo= {abc}")},
            "node_modules/alias": {"name": "real", "version": "3.0.0", "resolved": "https://registry.npmjs.org/real/-/real-3.0.0.tgz", "integrity": abc},
            "node_modules/linked": {"link": true, "resolved": "packages/linked"},
            "node_modules/git": {"version": "1.0.0", "resolved": "git+ssh://git@github.com/x/y.git#abc", "integrity": abc},
            "node_modules/old": {"version": "1.0.0", "resolved": "https://registry.npmjs.org/old/-/old-1.0.0.tgz", "integrity": "sha1-qUqqqqqqqqqqqqqqqqqqqqqqqqo="}
        }
    })
    .to_string();
    let parsed = parse_package_lock(&text);
    let pins: Vec<(&str, &str)> = parsed.pins.iter().map(|p| (p.name.as_str(), p.version.as_str())).collect();
    assert_eq!(pins, vec![("@scope/pkg", "1.0.0"), ("b", "2.0.0"), ("real", "3.0.0")]);
    assert!(parsed.pins.iter().all(|p| p.digest == abc));
    assert!(parsed.notes.iter().any(|n| n.contains("old 1.0.0") && n.contains("sha512")), "{:?}", parsed.notes);
    let old = parse_package_lock(r#"{"lockfileVersion": 1, "dependencies": {}}"#);
    assert!(old.pins.is_empty() && old.notes[0].contains("versions 2 and 3"), "{:?}", old.notes);
    assert!(parse_package_lock("not json").notes[0].contains("no JSON"));
    assert!(valid_npm_name("@scope/pkg") && valid_npm_name("left-pad") && !valid_npm_name("@scope/a/b") && !valid_npm_name("../x") && !valid_npm_name(".hidden"));
}

#[test]
fn a_lock_file_over_the_cap_is_cut_with_a_line_and_a_file_over_the_cap_is_refused() {
    let digest = "d".repeat(64);
    let text: String = (0..MOST_PINS + 2).map(|n| format!("p{n}==1.0 --hash=sha256:{digest}\n")).collect();
    let parsed = parse_requirements(&text);
    assert_eq!(parsed.pins.len(), MOST_PINS);
    assert!(parsed.notes.iter().any(|n| n.contains("the first 50000 are used")), "{:?}", parsed.notes.last());
    let dir = folder("cap");
    put(&dir.join("big"), &[0u8; 100]);
    assert!(read_capped(&dir.join("big"), 99).unwrap_err().contains("over 99 bytes"));
    assert_eq!(read_capped(&dir.join("big"), 100).unwrap().len(), 100);
}

// ---------------------------------------------------------------------------------------------------------------------------
// Keys, names and hashes

#[test]
fn a_key_is_the_same_for_the_same_pin_and_another_for_another_pin() {
    let pin = Pin { kind: Kind::Npm, name: "left-pad".into(), version: "1.3.0".into(), digest: "sha512-AAAA".into(), extra: String::new() };
    assert_eq!(key_of(&pin, "pool"), key_of(&pin.clone(), "pool"));
    assert!(cache::valid_id(&key_of(&pin, "pool")));
    let other_digest = Pin { digest: "sha512-AAAB".into(), ..pin.clone() };
    let other_version = Pin { version: "1.3.1".into(), ..pin.clone() };
    let other_kind = Pin { kind: Kind::Pip, ..pin.clone() };
    for other in [&other_digest, &other_version, &other_kind] {
        assert_ne!(key_of(&pin, "pool"), key_of(other, "pool"), "{other:?}");
    }
    assert_ne!(key_of(&pin, "pool"), key_of(&pin, "team"));
    // the lengths keep the fields apart: a name that takes the start of the version is another key
    let a = Pin { name: "ab".into(), version: "c".into(), ..pin.clone() };
    let b = Pin { name: "a".into(), version: "bc".into(), ..pin };
    assert_ne!(key_of(&a, "pool"), key_of(&b, "pool"));
}

#[test]
fn go_escapes_upper_case_letters_in_paths_and_versions() {
    assert_eq!(escape_go("github.com/BurntSushi/toml"), "github.com/!burnt!sushi/toml");
    assert_eq!(escape_go("github.com/Azure/azure-sdk-for-go"), "github.com/!azure/azure-sdk-for-go");
    assert_eq!(escape_go("v1.0.0-RC1"), "v1.0.0-!r!c1");
    assert_eq!(escape_go("golang.org/x/text"), "golang.org/x/text");
    assert!(valid_module_path("github.com/BurntSushi/toml") && !valid_module_path("a//b") && !valid_module_path("a/../b") && !valid_module_path("/abs") && !valid_module_path("a/b!c"));
    assert!(valid_go_version("v2.0.0+incompatible") && !valid_go_version("1.0.0") && !valid_go_version("v1/../x"));
}

#[test]
fn the_h1_hash_is_the_one_of_the_go_command() {
    // a real module zip and the hashes go.sum has for it
    assert_eq!(go_h1_zip(CAMELCASE_ZIP).unwrap(), "h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=");
    assert_eq!(go_h1_mod(CAMELCASE_MOD), "h1:yN2Sb0lFhZJUdVvtELVWefmrXpuZESvPmqwoZc+/fpc=");
    // a zip with a stored and a deflated file hashes as its plain files do (values of the dirhash formula, computed apart)
    let zip = zip_of(&[("m@v1.0.0/go.mod", &b"module m\n"[..], false), ("m@v1.0.0/a.go", &b"package a\n"[..], true)]);
    assert_eq!(go_h1_zip(&zip).unwrap(), "h1:+UDErt167SnNkpaY0KnEzIWeDaqj4NFsORQ19SRSMUg=");
    assert_eq!(go_h1_mod(b"module m\n"), "h1:ctOyyZcdkNeS11Bx/Hh8c9pcGuH4+y+pgNNtQl7rlJc=");
    // a cut zip is an error, never a panic
    assert!(go_h1_zip(&zip[..zip.len() - 30]).is_err());
    assert!(go_h1_zip(&zip[..10]).is_err());
    assert!(go_h1_zip(&CAMELCASE_ZIP[..CAMELCASE_ZIP.len() / 2]).is_err());
}

#[test]
fn output_names_that_an_entry_refuses_are_sanitized_and_the_entry_reads_back() {
    assert_eq!(output_name("foo_bar-1.0-py3-none-any.whl"), "foo_bar-1.0-py3-none-any.whl", "an underscore is a valid output name");
    assert_eq!(output_name("a b~c-1.0.whl"), "a-b-c-1.0.whl");
    assert_eq!(output_name("@scope/pkg-1.0.0.tgz"), "-scope-pkg-1.0.0.tgz");
    assert_eq!(output_name(".hidden"), "-.hidden");
    assert_eq!(output_name(""), "-");
    let long = format!("{}.whl", "x".repeat(300));
    assert!(output_name(&long).len() <= 200 && output_name(&long).ends_with(".whl"));
    let pin = Pin { kind: Kind::Pip, name: "foo-bar".into(), version: "1.0".into(), digest: "a".repeat(64), extra: String::new() };
    let key = key_of(&pin, "pool");
    let data = b"bytes".to_vec();
    let names = ["foo_bar-1.0-py3-none-any.whl", "@scope/pkg-1.0.0.tgz", ".hidden", long.as_str(), "a b\u{e9}"];
    for name in names {
        let entry = entry_of(&pin, &key, "pool", 1, name, &[(name.to_string(), data.as_slice())]);
        let back = Entry::parse(&entry.to_json()).unwrap_or_else(|why| panic!("{name}: {why}"));
        assert_eq!(back.crate_name, name, "the real name stays in the entry");
        assert_eq!(back.ecosystem, "pip");
    }
}

#[test]
fn an_integrity_gives_its_sha512_and_the_npm_cache_path() {
    let abc = "sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";
    assert_eq!(integrity_of(b"abc"), abc);
    assert_eq!(sha512_integrity(&format!("sha1-qUqqqqqqqqqqqqqqqqqqqqqqqqo= {abc}")).as_deref(), Some(abc));
    assert_eq!(sha512_integrity("sha1-qUqqqqqqqqqqqqqqqqqqqqqqqqo="), None);
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let path = cacache_path(Path::new("C"), abc).unwrap();
    assert_eq!(path, Path::new("C/sha512/dd/af/35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"));
    assert_eq!(npm_tarball_name("@scope/pkg", "1.0.0"), "scope-pkg-1.0.0.tgz");
    assert_eq!(pip_file_project("Foo_Bar-1.0-py3-none-any.whl"), Some(("foo-bar".to_string(), "1.0".to_string())));
    assert_eq!(pip_file_project("zope.interface-5.4.0.tar.gz"), Some(("zope-interface".to_string(), "5.4.0".to_string())));
}

// ---------------------------------------------------------------------------------------------------------------------------
// seed, then materialize

/// The module cache folder with camelcase in it, at the escaped path.
fn go_download(dir: &Path) -> PathBuf {
    let download = dir.join("download");
    let at = download.join("github.com/fatih/camelcase/@v");
    put(&at.join("v1.0.0.zip"), CAMELCASE_ZIP);
    put(&at.join("v1.0.0.mod"), CAMELCASE_MOD);
    put(&at.join("v1.0.0.info"), CAMELCASE_INFO);
    download
}

#[test]
fn go_modules_go_from_the_module_cache_to_the_cache_folder_and_into_a_goproxy_folder() {
    let dir = folder("go");
    let download = go_download(&dir);
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::GoMod, CAMELCASE_SUM, &download, &chain, "pool", 7).unwrap();
    assert_eq!((report.pins, report.stored, report.absent, report.refused), (1, 1, 0, 0), "{:?}", report.lines);
    let entry = chain.local.read_entries().pop().unwrap();
    assert_eq!((entry.ecosystem.as_str(), entry.crate_name.as_str(), entry.version.as_str(), entry.action.as_str()), ("gomod", "github.com/fatih/camelcase", "v1.0.0", "seed"));
    assert_eq!(entry.lane, "pin");
    let names: Vec<&str> = entry.outputs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["v1.0.0.info", "v1.0.0.mod", "v1.0.0.zip"]);
    // a second seed finds the entry
    assert_eq!(seed(Kind::GoMod, CAMELCASE_SUM, &download, &chain, "pool", 8).unwrap().kept, 1);

    let project = dir.join("project");
    put(&project.join("go.sum"), CAMELCASE_SUM.as_bytes());
    let out = dir.join("out");
    let cache_dir = dir.join("cache");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    assert_eq!(report.tallies["gomod"], Tally { pins: 1, written: 1, misses: 0, refused: 0 }, "{:?}", report.lines);
    let at = out.join("gomod/github.com/fatih/camelcase/@v");
    assert_eq!(fs::read(at.join("v1.0.0.zip")).unwrap(), CAMELCASE_ZIP);
    assert_eq!(fs::read(at.join("v1.0.0.mod")).unwrap(), CAMELCASE_MOD);
    assert_eq!(fs::read(at.join("v1.0.0.info")).unwrap(), CAMELCASE_INFO);
    assert_eq!(fs::read_to_string(at.join("list")).unwrap(), "v1.0.0\n");
    assert_eq!(report.env, vec![format!("GOPROXY=file://{}/gomod,https://proxy.golang.org,direct", out.display())]);
}

#[test]
fn a_module_whose_zip_differs_from_go_sum_is_refused_at_seed() {
    let dir = folder("go-bad");
    let download = go_download(&dir);
    let other = CAMELCASE_SUM.replace("hxNvNX", "hxNvNY");
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::GoMod, &other, &download, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.refused), (0, 1));
    assert!(report.lines.iter().any(|l| l.starts_with("skipped: github.com/fatih/camelcase v1.0.0: the zip hashes to h1:hxNvNX")), "{:?}", report.lines);
    // a go.sum without the /go.mod line gives nothing to check the .mod file with
    let zip_only = CAMELCASE_SUM.lines().next().unwrap();
    let report = seed(Kind::GoMod, zip_only, &download, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.refused), (0, 1), "{:?}", report.lines);
    // a pin whose files are missing is absent
    let report = seed(Kind::GoMod, "github.com/x/y v1.0.0 h1:hxNvNX/xYBp0ovncs8WyWZrOrpBNub/JfaMvbURyft8=\n", &download, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.absent), (0, 1));
    assert!(chain.local.keys().is_empty());
}

#[test]
fn pip_files_go_from_a_wheelhouse_to_the_cache_folder_and_into_a_find_links_folder() {
    let dir = folder("pip");
    let wheel = b"the bytes of a wheel of foo-bar 1.0".to_vec();
    let sdist = b"the bytes of an sdist of foo-bar 1.0".to_vec();
    let wheelhouse = dir.join("wheels");
    put(&wheelhouse.join("foo_bar-1.0-py3-none-any.whl"), &wheel);
    put(&wheelhouse.join("unrelated-2.0.tar.gz"), b"other");
    let lock = format!("foo-bar==1.0 \\\n  --hash=sha256:{} \\\n  --hash=sha256:{}\n", sha256_hex(&wheel), sha256_hex(&sdist));
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::Pip, &lock, &wheelhouse, &chain, "pool", 7).unwrap();
    assert_eq!((report.pins, report.stored, report.absent, report.refused), (2, 1, 1, 0), "{:?}", report.lines);
    let entry = chain.local.read_entries().pop().unwrap();
    assert_eq!(entry.crate_name, "foo_bar-1.0-py3-none-any.whl");
    assert_eq!(entry.outputs[0].name, "foo_bar-1.0-py3-none-any.whl");

    let project = dir.join("project");
    put(&project.join("requirements.txt"), lock.as_bytes());
    put(&project.join("requirements-dev.txt"), b"pytest>=8\n");
    let out = dir.join("out");
    let cache_dir = dir.join("cache");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    assert_eq!(report.tallies["pip"], Tally { pins: 2, written: 1, misses: 1, refused: 0 }, "{:?}", report.lines);
    assert_eq!(fs::read(out.join("pip/foo_bar-1.0-py3-none-any.whl")).unwrap(), wheel);
    assert_eq!(report.env, vec![format!("PIP_FIND_LINKS={}/pip", out.display())]);
}

#[test]
fn a_wheel_named_like_a_pin_with_other_bytes_is_refused_at_seed() {
    let dir = folder("pip-bad");
    let wheelhouse = dir.join("wheels");
    put(&wheelhouse.join("foo_bar-1.0-py3-none-any.whl"), b"poisoned");
    let lock = format!("foo-bar==1.0 --hash=sha256:{}\n", sha256_hex(b"the real wheel"));
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::Pip, &lock, &wheelhouse, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.refused), (0, 1), "{:?}", report.lines);
    assert!(report.lines.iter().any(|l| l.contains("foo_bar-1.0-py3-none-any.whl: its bytes match none of the pins of foo-bar 1.0")), "{:?}", report.lines);
    assert!(chain.local.keys().is_empty());
}

#[test]
fn npm_tarballs_go_from_a_folder_or_an_npm_cache_to_the_cache_folder_and_into_the_content_folder_of_npm() {
    let dir = folder("npm");
    let tarball = b"the bytes of the tarball of @scope/pkg 1.0.0".to_vec();
    let other = b"the bytes of left-pad 1.3.0".to_vec();
    let lock = serde_json::json!({
        "lockfileVersion": 3,
        "packages": {
            "": {"name": "root"},
            "node_modules/@scope/pkg": {"version": "1.0.0", "resolved": "https://registry.npmjs.org/@scope/pkg/-/pkg-1.0.0.tgz", "integrity": integrity_of(&tarball)},
            "node_modules/left-pad": {"version": "1.3.0", "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz", "integrity": integrity_of(&other)}
        }
    })
    .to_string();
    // a folder of tarballs: found by their digest, whatever their names
    let tarballs = dir.join("tarballs");
    put(&tarballs.join("anything.tgz"), &tarball);
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::Npm, &lock, &tarballs, &chain, "pool", 7).unwrap();
    assert_eq!((report.pins, report.stored, report.absent, report.refused), (2, 1, 1, 0), "{:?}", report.lines);
    let entry = chain.local.read_entries().pop().unwrap();
    assert_eq!((entry.crate_name.as_str(), entry.outputs[0].name.as_str()), ("@scope/pkg", "scope-pkg-1.0.0.tgz"));
    // an npm cache: found at the path of the integrity
    let npm_cache = dir.join("npm-home");
    put(&cacache_path(&npm_cache.join("_cacache/content-v2"), &integrity_of(&other)).unwrap(), &other);
    let report = seed(Kind::Npm, &lock, &npm_cache, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.absent, report.refused), (1, 1, 0), "{:?}", report.lines);

    let project = dir.join("project");
    put(&project.join("package-lock.json"), lock.as_bytes());
    let out = dir.join("out");
    let cache_dir = dir.join("cache");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    assert_eq!(report.tallies["npm"], Tally { pins: 2, written: 2, misses: 0, refused: 0 }, "{:?}", report.lines);
    let content = out.join("npm/_cacache/content-v2");
    assert_eq!(fs::read(cacache_path(&content, &integrity_of(&tarball)).unwrap()).unwrap(), tarball);
    assert_eq!(fs::read(cacache_path(&content, &integrity_of(&other)).unwrap()).unwrap(), other);
    assert_eq!(report.env, vec![format!("npm_config_cache={}/npm", out.display()), "npm_config_prefer_offline=true".to_string()]);
}

#[test]
fn a_tarball_named_like_a_pin_with_other_bytes_is_refused_at_seed() {
    let dir = folder("npm-bad");
    let lock = serde_json::json!({
        "lockfileVersion": 2,
        "packages": {"node_modules/@scope/pkg": {"version": "1.0.0", "resolved": "https://registry.npmjs.org/@scope/pkg/-/pkg-1.0.0.tgz", "integrity": integrity_of(b"real")}}
    })
    .to_string();
    let tarballs = dir.join("tarballs");
    put(&tarballs.join("scope-pkg-1.0.0.tgz"), b"poisoned");
    let chain = chain_in(&dir.join("cache"));
    let report = seed(Kind::Npm, &lock, &tarballs, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.refused), (0, 1), "{:?}", report.lines);
    // the same bytes in an npm cache at the path of the integrity
    let npm_cache = dir.join("npm-home");
    put(&cacache_path(&npm_cache.join("_cacache/content-v2"), &integrity_of(b"real")).unwrap(), b"poisoned");
    let report = seed(Kind::Npm, &lock, &npm_cache, &chain, "pool", 7).unwrap();
    assert_eq!((report.stored, report.refused), (0, 1), "{:?}", report.lines);
    assert!(chain.local.keys().is_empty());
}

#[test]
fn an_entry_whose_files_differ_from_the_pin_is_refused_at_materialize_and_nothing_is_written() {
    let dir = folder("poisoned");
    let cache_dir = dir.join("cache");
    let chain = chain_in(&cache_dir);
    // entries under the keys of the pins, made with other bytes (as a store that was written to by someone else would hold them)
    let real = b"the real tarball".to_vec();
    let npm_pin = Pin { kind: Kind::Npm, name: "left-pad".into(), version: "1.3.0".into(), digest: integrity_of(&real), extra: String::new() };
    let pip_pin = Pin { kind: Kind::Pip, name: "foo".into(), version: "1.0".into(), digest: sha256_hex(b"the real wheel"), extra: String::new() };
    let go_pin = parse_go_sum(CAMELCASE_SUM).pins.remove(0);
    let other_zip = zip_of(&[("github.com/fatih/camelcase@v1.0.0/x.go", &b"package x\n"[..], true)]);
    let poisoned: [(&Pin, &str, Vec<(String, Vec<u8>)>); 3] = [
        (&npm_pin, "left-pad", vec![("left-pad-1.3.0.tgz".to_string(), b"poisoned".to_vec())]),
        (&pip_pin, "foo-1.0-py3-none-any.whl", vec![("foo-1.0-py3-none-any.whl".to_string(), b"poisoned".to_vec())]),
        (&go_pin, "github.com/fatih/camelcase", vec![
            ("v1.0.0.info".to_string(), CAMELCASE_INFO.to_vec()),
            ("v1.0.0.mod".to_string(), CAMELCASE_MOD.to_vec()),
            ("v1.0.0.zip".to_string(), other_zip),
        ]),
    ];
    for (pin, unit, files) in poisoned {
        let key = key_of(pin, "pool");
        let named: Vec<(String, &[u8])> = files.iter().map(|(n, d)| (n.clone(), d.as_slice())).collect();
        let entry = entry_of(pin, &key, "pool", 1, unit, &named);
        let blobs: Vec<Vec<u8>> = files.into_iter().map(|(_, d)| d).collect();
        chain.save(&key, &entry, &blobs).unwrap();
    }
    let project = dir.join("project");
    put(&project.join("go.sum"), CAMELCASE_SUM.as_bytes());
    put(&project.join("requirements.txt"), format!("foo==1.0 --hash=sha256:{}\n", pip_pin.digest).as_bytes());
    let lock = serde_json::json!({"lockfileVersion": 3, "packages": {"node_modules/left-pad": {"version": "1.3.0", "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz", "integrity": npm_pin.digest}}});
    put(&project.join("package-lock.json"), lock.to_string().as_bytes());
    let out = dir.join("out");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    for word in ["gomod", "pip", "npm"] {
        assert_eq!(report.tallies[word], Tally { pins: 1, written: 0, misses: 0, refused: 1 }, "{word}: {:?}", report.lines);
    }
    assert!(report.lines.iter().any(|l| l.contains("the zip hashes to")), "{:?}", report.lines);
    assert!(report.lines.iter().any(|l| l.contains("other bytes than the pin sha256")), "{:?}", report.lines);
    assert!(report.lines.iter().any(|l| l.contains("other bytes than the integrity")), "{:?}", report.lines);
    assert!(report.env.is_empty());
    assert!(!out.join("gomod").exists() && !out.join("pip").exists() && !out.join("npm").exists());
}

#[test]
fn materialize_counts_misses_and_reads_only_the_lock_files_with_pins() {
    let dir = folder("misses");
    let project = dir.join("project");
    put(&project.join("go.sum"), CAMELCASE_SUM.as_bytes());
    put(&project.join("requirements.txt"), b"flask>=3\n");
    let cache_dir = dir.join("cache");
    let out = dir.join("out");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    assert_eq!(report.tallies.len(), 1, "{:?}", report.tallies);
    assert_eq!(report.tallies["gomod"], Tally { pins: 1, written: 0, misses: 1, refused: 0 });
    assert!(report.env.is_empty());
    let found: Vec<Kind> = lock_files(&project).into_iter().map(|(kind, _)| kind).collect();
    assert_eq!(found, [Kind::GoMod, Kind::Pip]);
}

#[cfg(unix)]
#[test]
fn a_lock_file_that_is_a_link_out_of_the_project_is_not_read_and_its_text_is_in_no_line() {
    let dir = folder("links");
    let project = dir.join("project");
    put(&dir.join("private"), b"machine example.org the-secret-word\nthe-secret-name==1 --hash=sha256:the-secret-hash\n");
    put(&project.join("locks/go.sum"), CAMELCASE_SUM.as_bytes());
    let link = |to: &Path, name: &str| std::os::unix::fs::symlink(to, project.join(name)).unwrap();
    link(Path::new("locks/go.sum"), "go.sum");
    link(&dir.join("private"), "requirements.txt");
    link(&dir.join("private"), "package-lock.json");
    let cache_dir = dir.join("cache");
    let report = materialize(&project, &dir.join("out"), "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    // the link that stays in the project is read
    assert_eq!((report.tallies.len(), report.tallies["gomod"].pins), (1, 1), "{:?}", report.tallies);
    let said = report.lines.join("\n");
    assert!(said.contains("requirements.txt: not read") && said.contains("package-lock.json: not read") && !said.contains("the-secret"), "{said}");
}

#[test]
fn a_note_about_a_line_names_its_number_and_not_its_words() {
    let sums = parse_go_sum("machine example.org the-secret-word\n");
    let pins = parse(Kind::Pip, "the-secret-name>=1 --hash=sha256:the-secret-hash\n");
    for notes in [sums.notes, pins.notes] {
        assert!(!notes.is_empty() && notes.iter().all(|note| note.contains("line 1") && !note.contains("the-secret")), "{notes:?}");
    }
}

#[test]
fn before_a_step_a_project_without_lock_files_writes_nothing_and_says_nothing() {
    let dir = folder("before-none");
    let (env, lines) = before_step(&dir, &dir.join("out"));
    assert!(env.is_empty() && lines.is_empty());
    assert!(!dir.join("out").exists());
}

#[test]
fn before_a_step_an_out_folder_that_cannot_be_made_is_one_line_and_no_variables() {
    let dir = folder("before-bad-out");
    put(&dir.join("go.sum"), CAMELCASE_SUM.as_bytes());
    put(&dir.join("blocker"), b"a file");
    let (env, lines) = before_step(&dir, &dir.join("blocker").join("out"));
    assert!(env.is_empty());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("seed: skipped: "), "{lines:?}");
}

#[test]
fn each_run_gets_a_folder_of_its_own_and_an_existing_folder_is_never_taken() {
    let dir = folder("run-folder");
    let root = dir.join("seed-out");
    let (a, b) = (run_folder(&root).unwrap(), run_folder(&root).unwrap());
    assert_ne!(a, b);
    assert!(a.is_dir() && b.is_dir() && a.starts_with(fs::canonicalize(&root).unwrap()));
    assert_eq!(fs::read_dir(&a).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
    }
    // a folder that is there already is refused by the way it is made
    assert!(fs::DirBuilder::new().create(&a).is_err());
}

#[cfg(unix)]
#[test]
fn the_folder_of_a_guest_is_read_only_and_goes_unread_with_its_files() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("read-only");
    let root = dir.join("seed-out");
    let run = run_folder(&root).unwrap();
    put(&run.join("gomod/x/@v/v1.zip"), b"zip");
    make_read_only(&run).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&run), mode(&run.join("gomod/x/@v")), mode(&run.join("gomod/x/@v/v1.zip"))), (0o555, 0o555, 0o444));
    // removed with its files, below the root only
    remove_run_folder(&root, &run).unwrap();
    assert!(!run.exists());
    assert!(remove_run_folder(&root, &root).is_err());
    assert!(remove_run_folder(&root, &dir).is_err());
}

#[test]
fn the_variables_of_a_guest_name_the_folder_at_seed() {
    let run = Path::new("/store/seed-out/7-9");
    let env = vec![("GOPROXY".to_string(), "file:///store/seed-out/7-9/gomod,https://proxy.golang.org,direct".to_string())];
    assert_eq!(for_guest(run, &env), [("GOPROXY".to_string(), "file:///seed/gomod,https://proxy.golang.org,direct".to_string())]);
}

#[test]
fn a_file_of_the_cache_that_differs_from_its_hash_is_refused_and_nothing_of_it_is_written() {
    let dir = folder("pin-before-mount");
    let download = go_download(&dir);
    let cache_dir = dir.join("cache");
    let chain = chain_in(&cache_dir);
    assert_eq!(seed(Kind::GoMod, CAMELCASE_SUM, &download, &chain, "pool", 7).unwrap().stored, 1);
    // another file takes the place of the zip in the cache folder
    let mut changed = 0;
    let mut stack = vec![cache_dir.clone()];
    while let Some(at) = stack.pop() {
        for item in fs::read_dir(&at).unwrap().flatten() {
            let path = item.path();
            if path.is_dir() {
                stack.push(path);
            } else if fs::read(&path).is_ok_and(|bytes| bytes == CAMELCASE_ZIP) {
                fs::write(&path, b"other bytes").unwrap();
                changed += 1;
            }
        }
    }
    if changed == 0 {
        eprintln!("skipped: the store keeps the files in another form than the bytes of the zip");
        return;
    }
    let project = dir.join("project");
    put(&project.join("go.sum"), CAMELCASE_SUM.as_bytes());
    let out = dir.join("out");
    let report = materialize(&project, &out, "pool", &|_kind: Kind| Ok(chain_in(&cache_dir))).unwrap();
    assert_eq!(report.tallies["gomod"].written, 0, "{:?}", report.lines);
    assert_eq!(report.tallies["gomod"].refused + report.tallies["gomod"].misses, 1, "{:?}", report.lines);
    assert!(!out.join("gomod/github.com/fatih/camelcase/@v/v1.0.0.zip").exists());
    assert!(report.env.is_empty());
}
