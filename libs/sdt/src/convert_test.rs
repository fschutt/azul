use super::*;
use crate::{
    app::{App, Declared, Load, Network, Persist, Runtime},
    fixtures::{self, both, inputs, keyset, make as make_old, open_bridge, pseudo, rng, Keyset, SITE_ID},
    sdtfile::OpenOptions as NewOptions,
    sitemeta::Kind,
    text::hex,
};

fn hosts() -> Vec<String> {
    vec!["docs.example.org".to_string()]
}

fn how(hosts: &[String], version: Option<u64>) -> Conversion<'_> {
    Conversion { hosts, version, built_at: 1_797_400_000, generator: "azproxy 0.2.0", program_version: "0.2.0" }
}

fn new_options() -> NewOptions {
    NewOptions { limits: Limits::default(), program_version: "0.2.0".to_string(), publisher: None }
}

fn files3() -> Vec<(&'static str, Vec<u8>)> {
    vec![("/index.html", b"<p>hello</p>".to_vec()), ("/a/b.css", b"body{}".repeat(100)), ("/photo.bin", pseudo(3000, 4))]
}

fn old_site(keys: &Keyset, files: &[(&str, Vec<u8>)]) -> Container<Vec<u8>> {
    let (bytes, _) = make_old(&fixtures::build(keys), keys, &inputs(files), true, &Limits::default()).unwrap();
    open_bridge(bytes, keys).unwrap()
}

fn convert_to_vec(old: &Container<Vec<u8>>, keys: &Keyset, how: &Conversion<'_>, limits: &Limits) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    convert(old, how, &keys.owner, limits, &mut rng(), &mut out)?;
    Ok(out)
}

#[test]
fn an_old_site_becomes_a_zip_with_the_same_publisher_site_id_and_files() {
    for keys in both() {
        let files = files3();
        let old = old_site(&keys, &files);
        let hosts = hosts();
        let (bytes, written) = convert(&old, &how(&hosts, None), &keys.owner, &Limits::default(), &mut rng(), Vec::new()).unwrap();
        assert_eq!(written.entries, 3);
        assert_eq!(written.size, bytes.len() as u64);
        assert_eq!(written.publisher, keys.owner.publisher(), "the publisher id stays, so no proxy is pinned again");
        let file = sdtfile::open(&bytes, &new_options()).unwrap();
        assert_eq!(file.sig.publisher, keys.owner.publisher());
        assert_eq!(file.sig.suite, keys.owner.suite);
        let generated = file.meta.generated.as_ref().unwrap();
        assert_eq!(generated.site_id, hex(&SITE_ID), "the site id is taken over, so a proxy takes the file as the next version of the site");
        assert_eq!(generated.version, old.manifest().version, "no version given: the version of the old file");
        assert_eq!((generated.built_at, generated.generator.as_str()), (1_797_400_000, "azproxy 0.2.0"));
        assert_eq!(file.meta.site.name, "A page");
        assert_eq!(file.meta.site.kind, Kind::Static);
        assert_eq!(file.meta.site.hosts, hosts);
        assert_eq!(file.meta.routes.index, old.manifest().index);
        assert_eq!(file.meta.routes.not_found, "/404.html");
        let mut got = Vec::new();
        file.verify_all(&bytes, |entry, data| {
            got.push((entry.name.clone(), data));
            Ok(())
        })
        .unwrap();
        let mut want: Vec<(String, Vec<u8>)> = files.iter().map(|(path, data)| (format!("files{path}"), data.clone())).collect();
        want.sort();
        assert_eq!(got, want, "every file comes back with the bytes it had");
    }
}

#[test]
fn a_conversion_is_repeatable() {
    let keys = keyset();
    let old = old_site(&keys, &files3());
    let hosts = hosts();
    let first = convert_to_vec(&old, &keys, &how(&hosts, None), &Limits::default()).unwrap();
    let second = convert_to_vec(&old, &keys, &how(&hosts, None), &Limits::default()).unwrap();
    assert_eq!(first, second);
}

#[test]
fn the_version_is_the_one_asked_for_or_the_one_of_the_old_file() {
    let keys = keyset();
    let old = old_site(&keys, &files3());
    let hosts = hosts();
    let version = |asked: Option<u64>| {
        let bytes = convert_to_vec(&old, &keys, &how(&hosts, asked), &Limits::default()).unwrap();
        sdtfile::open(&bytes, &new_options()).unwrap().meta.generated.unwrap().version
    };
    assert_eq!(version(Some(7)), 7);
    assert_eq!(version(None), old.manifest().version);
    assert_eq!(version(Some(0)), 1, "a version is at least 1");
}

#[test]
fn an_old_app_keeps_its_shell_runtimes_and_requirements() {
    let keys = keyset();
    let mut build = fixtures::build(&keys);
    build.declared = Declared {
        app: Some(App { shell: "/app.html".to_string(), persist: Persist::Opfs, quota_mb: 512, network: Network::Hosts(vec!["api.example.org".to_string()]) }),
        runtimes: vec![Runtime { id: "php".to_string(), src: "/runtime/php.wasm".to_string(), size: 99, load: Load::Interaction, requires: vec!["wasm".to_string()] }],
        requires: vec!["opfs".to_string()],
    };
    let files = [("/app.html", b"<p>shell</p>".to_vec()), ("/index.html", b"i".to_vec()), ("/runtime/php.wasm", pseudo(300_000, 9))];
    let (old_bytes, _) = make_old(&build, &keys, &inputs(&files), true, &Limits::default()).unwrap();
    let old = open_bridge(old_bytes, &keys).unwrap();
    let hosts = hosts();
    let bytes = convert_to_vec(&old, &keys, &how(&hosts, None), &Limits::default()).unwrap();
    let file = sdtfile::open(&bytes, &new_options()).unwrap();
    assert_eq!(file.meta.site.kind, Kind::ClientRun);
    let client = file.meta.client.as_ref().unwrap();
    let app = client.app.as_ref().unwrap();
    assert_eq!((app.shell.as_str(), app.persist, app.quota_mb), ("/app.html", Persist::Opfs, 512));
    assert_eq!(app.network, Network::Hosts(vec!["api.example.org".to_string()]));
    assert_eq!(client.runtimes.len(), 1);
    assert_eq!((client.runtimes[0].id.as_str(), client.runtimes[0].src.as_str(), client.runtimes[0].load), ("php", "/runtime/php.wasm", Load::Interaction));
    assert_eq!(client.runtimes[0].requires, ["wasm"]);
    assert_eq!(client.requires, ["opfs"]);
    file.verify_all(&bytes, |_, _| Ok(())).unwrap();
}

#[test]
fn an_old_file_over_a_cap_is_refused_before_any_body_is_read_and_nothing_is_written() {
    // S1 of the scan of 2026-12-17: the lengths of all bodies are added up first, and each cap names its setting.
    let keys = keyset();
    let old = old_site(&keys, &files3());
    let hosts = hosts();
    for (limits, setting) in [
        (Limits { unpacked_bytes: 10, ..Limits::default() }, "unpacked-bytes"),
        (Limits { entries: 2, ..Limits::default() }, "entries"),
        (Limits { entry_bytes: 1000, ..Limits::default() }, "entry-bytes"),
    ] {
        let mut out = Vec::new();
        let error = convert(&old, &how(&hosts, None), &keys.owner, &limits, &mut rng(), &mut out).unwrap_err();
        assert_eq!(error.code, "sdt-too-large", "{error}");
        assert!(error.detail.contains(&format!("--limit {setting}=")), "{setting}: {error}");
        assert!(out.is_empty(), "{setting}: a refused conversion writes no byte");
    }
}

#[test]
fn hosts_and_names_that_the_new_form_refuses_are_refused_with_their_place() {
    let keys = keyset();
    let old = old_site(&keys, &files3());
    let go = |hosts: &[String]| convert_to_vec(&old, &keys, &how(hosts, None), &Limits::default()).unwrap_err();
    let error = go(&["Docs.Example.org".to_string()]);
    assert_eq!(error.code, "sdt-toml-value");
    assert!(error.detail.contains("lower case"), "{error}");
    assert_eq!(go(&[]).code, "sdt-toml-missing");
    assert_eq!(go(&["a.example.org".to_string(), "a.example.org".to_string()]).code, "sdt-toml-value");
}

#[test]
fn a_name_with_quotes_and_backslashes_comes_back_as_it_was() {
    let keys = keyset();
    let mut build = fixtures::build(&keys);
    build.name = "A \"quoted\" \\ page".to_string();
    let (old_bytes, _) = make_old(&build, &keys, &inputs(&files3()), true, &Limits::default()).unwrap();
    let old = open_bridge(old_bytes, &keys).unwrap();
    let hosts = hosts();
    let bytes = convert_to_vec(&old, &keys, &how(&hosts, None), &Limits::default()).unwrap();
    assert_eq!(sdtfile::open(&bytes, &new_options()).unwrap().meta.site.name, "A \"quoted\" \\ page");
}
