use super::*;
use crate::json;

const B: u64 = 1 << 20;

fn row(path: &str, body: &[u8], block: u64, offset: u64) -> FileRow {
    let sha256 = crate::suite::Suite::V1.digest(&[body]);
    FileRow {
        path: path.to_string(),
        content_type: "text/html; charset=utf-8".to_string(),
        bodies: vec![Body { enc: Enc::Identity, block, offset, length: body.len() as u64, sha256 }],
        etag: FileRow::etag_of(&sha256),
        hot: false,
        immutable: false,
    }
}

fn sample() -> Manifest {
    Manifest {
        name: "n".to_string(),
        lang: None,
        start_url: "/".to_string(),
        scope: "/".to_string(),
        site_id: [1; 16],
        container_id: [2; 16],
        version: 5,
        built_at: 9,
        generator: "g".to_string(),
        base: "any".to_string(),
        entry: Some("/index.html".to_string()),
        not_found: None,
        index: vec!["index.html".to_string()],
        block_log2: 20,
        block_count: 1,
        epoch: 0,
        icons: Vec::new(),
        declared: Declared::default(),
        files: vec![row("/index.html", b"hello", 0, 0)],
    }
}

fn context_for(manifest: &Manifest) -> Context {
    Context { site_id: manifest.site_id, container_id: manifest.container_id, version: manifest.version, block_log2: manifest.block_log2, block_count: manifest.block_count }
}

fn read_text(text: &str, context: &Context, limits: &Limits) -> Result<Manifest> {
    from_json(&json::parse(text.as_bytes(), 1 << 21)?, context, limits)
}

fn read(text: &str) -> Result<Manifest> {
    read_text(text, &context_for(&sample()), &Limits::default())
}

fn text_of(manifest: &Manifest) -> String {
    json::to_text(&manifest.to_json())
}

fn edited(from: &str, to: &str) -> String {
    let text = text_of(&sample());
    assert!(text.contains(from), "the sample has no {from:?}: {text}");
    text.replace(from, to)
}

fn code(text: &str) -> &'static str {
    read(text).unwrap_err().code
}

#[test]
fn the_sample_reads_back_as_itself() {
    assert_eq!(read(&text_of(&sample())).unwrap(), sample());
}

#[test]
fn a_manifest_with_every_optional_member_reads_back_as_itself() {
    let mut manifest = sample();
    manifest.lang = Some("de".to_string());
    manifest.not_found = Some("/404.html".to_string());
    manifest.icons = vec!["/icon.png".to_string()];
    manifest.block_count = 3;
    manifest.files.push(row("/404.html", b"gone", 0, 5));
    manifest.files.push(row("/icon.png", b"png", 0, 9));
    manifest.files[1].hot = true;
    manifest.files[2].immutable = true;
    assert_eq!(read_text(&text_of(&manifest), &context_for(&manifest), &Limits::default()).unwrap(), manifest);
}

#[test]
fn the_ids_the_version_and_the_grid_must_be_the_ones_of_the_head() {
    let text = text_of(&sample());
    for context in [
        Context { site_id: [9; 16], ..context_for(&sample()) },
        Context { container_id: [9; 16], ..context_for(&sample()) },
        Context { version: 6, ..context_for(&sample()) },
        Context { block_log2: 19, ..context_for(&sample()) },
    ] {
        let error = read_text(&text, &context, &Limits::default()).unwrap_err();
        assert_eq!(error.rule, 4, "{error}");
    }
}

#[test]
fn a_format_this_build_does_not_read_is_refused() {
    assert_eq!(code(&edited("\"format\":1", "\"format\":2")), "sdt-reject-format");
}

#[test]
fn everything_the_cut_leaves_out_is_refused_as_not_in_the_cut() {
    for name in REFUSED {
        let error = read(&edited("\"format\":1,", &format!("\"format\":1,\"{name}\":[],"))).unwrap_err();
        assert_eq!(error.kind, crate::error::Kind::NotInCut, "{name}: {error}");
        assert!(error.detail.contains(name), "{error}");
    }
}

#[test]
fn a_critical_name_is_read_when_it_is_understood_and_refused_when_it_is_not() {
    assert!(read(&edited("\"format\":1,", "\"format\":1,\"crit\":[\"files\",\"entry\"],")).is_ok());
    let error = read(&edited("\"format\":1,", "\"format\":1,\"crit\":[\"quantum\"],")).unwrap_err();
    assert_eq!((error.rule, error.code), (20, "sdt-reject-crit-name"));
    assert_eq!(code(&edited("\"format\":1,", "\"format\":1,\"crit\":[1],")), "sdt-reject-member");
    assert_eq!(code(&edited("\"format\":1,", "\"format\":1,\"crit\":\"files\",")), "sdt-reject-member");
}

#[test]
fn a_member_that_is_not_critical_and_not_known_is_ignored() {
    assert!(read(&edited("\"format\":1,", "\"format\":1,\"future\":{\"a\":[1,2]},")).is_ok());
    assert!(read(&edited("\"name\":\"n\"", "\"name\":\"n\",\"shortcuts\":[]")).is_ok());
}

#[test]
fn the_base_must_be_any_or_the_root() {
    assert!(read(&edited("\"base\":\"any\"", "\"base\":\"/\"")).is_ok());
    let error = read(&edited("\"base\":\"any\"", "\"base\":\"/blog/\"")).unwrap_err();
    assert_eq!((error.rule, error.code), (13, "sdt-reject-base"));
}

#[test]
fn a_trailing_slash_rule_other_than_keep_is_not_in_the_cut() {
    let error = read(&edited("\"trailing_slash\":\"keep\"", "\"trailing_slash\":\"add\"")).unwrap_err();
    assert_eq!(error.kind, crate::error::Kind::NotInCut);
}

#[test]
fn a_row_of_another_kind_a_status_or_a_header_is_refused() {
    let alias = read(&edited("\"kind\":\"file\"", "\"kind\":\"alias\"")).unwrap_err();
    assert_eq!(alias.kind, crate::error::Kind::NotInCut);
    let unknown = read(&edited("\"kind\":\"file\"", "\"kind\":\"symlink\"")).unwrap_err();
    assert_eq!((unknown.rule, unknown.code), (10, "sdt-reject-kind"));
    let moved = read(&edited("\"kind\":\"file\"", "\"kind\":\"file\",\"status\":301")).unwrap_err();
    assert_eq!(moved.kind, crate::error::Kind::NotInCut);
    assert!(read(&edited("\"kind\":\"file\"", "\"kind\":\"file\",\"status\":200")).is_ok());
    let odd = read(&edited("\"kind\":\"file\"", "\"kind\":\"file\",\"status\":299")).unwrap_err();
    assert_eq!((odd.rule, odd.code), (10, "sdt-reject-status"));
    let header = read(&edited("\"kind\":\"file\"", "\"kind\":\"file\",\"headers\":{\"X-A\":\"b\"}")).unwrap_err();
    assert_eq!(header.kind, crate::error::Kind::NotInCut);
}

#[test]
fn a_content_type_must_be_a_plain_media_type() {
    for bad in ["", "texthtml", "text/html\\tx", "text/\\u00e9"] {
        assert_eq!(code(&edited("\"type\":\"text/html; charset=utf-8\"", &format!("\"type\":\"{bad}\""))), "sdt-reject-type", "{bad:?}");
    }
}

#[test]
fn the_etag_is_the_hash_of_the_body() {
    assert_eq!(code(&edited(&sample().files[0].etag, "AAAAAAAAAAAAAAAAAAAAAA")), "sdt-reject-etag");
}

#[test]
fn the_bodies_are_checked() {
    assert_eq!(code(&edited("\"enc\":\"identity\"", "\"enc\":\"zstd\"")), "sdt-reject-enc");
    let gzip = read(&edited("\"enc\":\"identity\"", "\"enc\":\"gzip\"")).unwrap_err();
    assert_eq!(gzip.kind, crate::error::Kind::NotInCut);
    assert_eq!(code(&edited("\"bodies\":[", "\"bodies\":[],\"x\":[")), "sdt-reject-member");
    assert_eq!(code(&edited(&crate::text::hex(&sample().files[0].bodies[0].sha256), "zz")), "sdt-reject-member");
}

#[test]
fn a_body_that_does_not_fit_its_blocks_is_refused_by_rule_11() {
    let fail = |block, offset, length, count| check_geometry("/p", block, offset, length, B, count).unwrap_err();
    assert!(check_geometry("/p", 0, 0, 5, B, 1).is_ok());
    assert!(check_geometry("/p", 0, B - 5, 5, B, 1).is_ok());
    assert!(check_geometry("/p", 0, 0, 0, B, 0).is_ok());
    assert!(check_geometry("/p", 1, 0, 2 * B, B, 3).is_ok());
    assert!(check_geometry("/p", 0, 0, B / 4, B, 1).is_ok());
    for error in [fail(1, 0, 0, 2).rule, fail(1, 0, 5, 1).rule, fail(0, B - 4, 5, 1).rule, fail(0, 1, B / 2, 1).rule, fail(0, 0, 2 * B, 1).rule, fail(2, 0, 2 * B, 3).rule, fail(u64::MAX, 0, 1, 1).rule] {
        assert_eq!(error, 11);
    }
    assert_eq!(fail(0, 1, 0, 1).code, "sdt-reject-body");
    assert!(check_geometry("/p", 0, u64::MAX, 5, B, 1).is_err());
}

#[test]
fn the_paths_are_checked_by_rule_9() {
    let two = |second: &str| {
        let mut manifest = sample();
        manifest.block_count = 2;
        manifest.files.push(row(second, b"x", 1, 0));
        read_text(&text_of(&manifest), &context_for(&manifest), &Limits::default())
    };
    assert!(two("/other.html").is_ok());
    assert_eq!(two("/index.html").unwrap_err().code, "sdt-reject-path-duplicate");
    assert_eq!(two("/INDEX.html").unwrap_err().code, "sdt-reject-path-case");
    assert_eq!(two("/a/../b").unwrap_err().code, "sdt-reject-path-segment");
    assert_eq!(two("rel.html").unwrap_err().code, "sdt-reject-path-form");
    assert_eq!(two("/a\\\\b").unwrap_err().code, "sdt-reject-path-char");
    assert_eq!(two("/a//b").unwrap_err().code, "sdt-reject-path-segment");
    assert_eq!(two("/e\u{301}.html").unwrap_err().code, "sdt-reject-path-nfc");
}

#[test]
fn the_scope_holds_every_path_and_the_start_url() {
    let mut manifest = sample();
    manifest.scope = "/docs/".to_string();
    manifest.start_url = "/docs/".to_string();
    manifest.entry = None;
    manifest.files = vec![row("/docs/a.html", b"a", 0, 0)];
    let ok = read_text(&text_of(&manifest), &context_for(&manifest), &Limits::default());
    assert!(ok.is_ok(), "{ok:?}");
    manifest.start_url = "/".to_string();
    let error = read_text(&text_of(&manifest), &context_for(&manifest), &Limits::default()).unwrap_err();
    assert_eq!((error.rule, error.code), (16, "sdt-reject-scope"));
    manifest.start_url = "/docs/".to_string();
    manifest.files.push(row("/other.html", b"o", 0, 1));
    let error = read_text(&text_of(&manifest), &context_for(&manifest), &Limits::default()).unwrap_err();
    assert_eq!((error.rule, error.code), (16, "sdt-reject-scope"));
    assert_eq!(read(&edited("\"scope\":\"/\"", "\"scope\":\"./\"")).unwrap().scope, "/");
    assert_eq!(code(&edited("\"scope\":\"/\"", "\"scope\":\"docs/\"")), "sdt-reject-scope");
}

#[test]
fn every_name_that_must_resolve_does() {
    let error = read(&edited("\"entry\":\"/index.html\"", "\"entry\":\"/nope.html\"")).unwrap_err();
    assert_eq!((error.rule, error.code), (17, "sdt-reject-closure"));
    assert_eq!(code(&edited("\"entry\":\"/index.html\"", "\"entry\":\"/index.html\",\"not_found\":\"/404.html\"")), "sdt-reject-closure");
    assert_eq!(code(&edited("\"sdt\":{", "\"icons\":[{\"src\":\"/nope.png\"}],\"sdt\":{")), "sdt-reject-closure");
    assert!(read(&edited("\"sdt\":{", "\"icons\":[{\"src\":\"/index.html\"}],\"sdt\":{")).is_ok());
}

#[test]
fn the_counts_must_be_the_files_and_the_blocks() {
    let error = read(&edited("\"counts\":{\"files\":1,\"blocks\":1}", "\"counts\":{\"files\":2,\"blocks\":1}")).unwrap_err();
    assert_eq!((error.rule, error.code), (3, "sdt-reject-counts"));
    assert_eq!(code(&edited("\"counts\":{\"files\":1,\"blocks\":1}", "\"counts\":{\"files\":1,\"blocks\":9}")), "sdt-reject-counts");
}

#[test]
fn the_index_names_are_plain_file_names() {
    assert!(read(&edited("\"index\":[\"index.html\"]", "\"index\":[\"index.html\",\"default.htm\"]")).is_ok());
    for bad in ["a/b", "..", ".", "", "a\\\\b"] {
        assert_eq!(code(&edited("\"index\":[\"index.html\"]", &format!("\"index\":[\"{bad}\"]"))), "sdt-reject-path-segment", "{bad:?}");
    }
    assert_eq!(code(&edited("\"index\":[\"index.html\"]", "\"index\":[\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]")), "sdt-reject-member");
}

#[test]
fn the_limits_are_caps_with_a_diagnostic() {
    let text = text_of(&sample());
    let few = Limits { entries: 0, ..Limits::default() };
    let error = read_text(&text, &context_for(&sample()), &few).unwrap_err();
    assert_eq!((error.kind, error.code), (crate::error::Kind::TooLarge, "sdt-too-large"));
    assert!(error.detail.contains("entries"), "{error}");
    let small = Limits { entry_bytes: 4, ..Limits::default() };
    let error = read_text(&text, &context_for(&sample()), &small).unwrap_err();
    assert!(error.detail.contains("entry-bytes"), "{error}");
    let short = Limits { path_bytes: 5, ..Limits::default() };
    assert_eq!(read_text(&text, &context_for(&sample()), &short).unwrap_err().code, "sdt-reject-path-length");
}

#[test]
fn a_manifest_that_is_no_object_or_has_no_sdt_is_refused() {
    assert_eq!(code("[]"), "sdt-reject-member");
    assert_eq!(code("{\"name\":\"n\",\"start_url\":\"/\",\"scope\":\"/\"}"), "sdt-reject-member");
    assert_eq!(code(&edited("\"name\":\"n\",", "")), "sdt-reject-member");
}

#[test]
fn files_in_sealed_pages_are_not_in_the_cut() {
    let error = read(&edited("\"files\":[{", "\"files\":{\"pages\":1},\"unused\":[{")).unwrap_err();
    assert_eq!(error.kind, crate::error::Kind::NotInCut);
}

fn app_manifest() -> Manifest {
    use crate::app::{App, Load, Network, Persist, Runtime};
    let mut manifest = sample();
    let mut wasm = row("/runtime/php.wasm", b"\0asm", 0, 10);
    wasm.content_type = "application/wasm".to_string();
    wasm.hot = true;
    manifest.files.push(row("/app.html", b"shell", 0, 5));
    manifest.files.push(wasm);
    manifest.declared = Declared {
        app: Some(App { shell: "/app.html".to_string(), persist: Persist::Opfs, quota_mb: 512, network: Network::Hosts(vec!["api.example.org".to_string(), "*.cdn.example.org".to_string()]) }),
        runtimes: vec![Runtime { id: "php".to_string(), src: "/runtime/php.wasm".to_string(), size: 4, load: Load::Interaction, requires: vec!["wasm".to_string()] }],
        requires: vec!["own-service-worker".to_string(), "cross-origin-isolation".to_string(), "opfs".to_string()],
    };
    manifest
}

fn read_app(manifest: &Manifest) -> Result<Manifest> {
    read_text(&text_of(manifest), &context_for(&sample()), &Limits::default())
}

#[test]
fn an_app_reads_back_as_itself_and_is_named_in_crit() {
    let manifest = app_manifest();
    let text = text_of(&manifest);
    assert!(text.contains("\"crit\":[\"app\",\"requires\",\"runtimes\"]"), "{text}");
    assert!(text.contains("\"kind\":\"client-run\""), "{text}");
    assert_eq!(read_app(&manifest).unwrap(), manifest);
    let mut none = app_manifest();
    none.declared.app.as_mut().unwrap().network = crate::app::Network::None;
    assert_eq!(read_app(&none).unwrap(), none);
    assert!(!text_of(&sample()).contains("crit"), "a plain site writes no crit");
}

#[test]
fn the_members_of_an_app_are_understood_and_the_service_worker_is_not() {
    for name in ["app", "runtimes", "requires"] {
        assert!(UNDERSTOOD.contains(&name), "{name}");
        assert!(!REFUSED.contains(&name), "{name}");
    }
    let error = read(&edited("\"format\":1,", "\"format\":1,\"serviceworker\":{\"src\":\"/sw.js\"},")).unwrap_err();
    assert_eq!(error.kind, crate::error::Kind::NotInCut);
}

#[test]
fn an_app_that_does_not_fit_its_files_or_its_words_is_refused() {
    let change = |edit: &dyn Fn(&mut Manifest)| {
        let mut manifest = app_manifest();
        edit(&mut manifest);
        let error = read_app(&manifest).unwrap_err();
        (error.rule, error.code)
    };
    assert_eq!(change(&|m| m.declared.app.as_mut().unwrap().shell = "/missing.html".to_string()), (17, "sdt-reject-closure"));
    assert_eq!(change(&|m| m.declared.runtimes[0].src = "/missing.wasm".to_string()), (17, "sdt-reject-closure"));
    assert_eq!(change(&|m| m.declared.runtimes[0].size = 5), (15, "sdt-reject-runtime"));
    assert_eq!(change(&|m| m.files[2].content_type = "application/octet-stream".to_string()), (15, "sdt-reject-runtime"));
    assert_eq!(change(&|m| m.declared.requires = vec!["gps".to_string()]), (15, "sdt-reject-member"));
    assert_eq!(change(&|m| m.declared.requires.retain(|word| word != "opfs")), (15, "sdt-reject-requires"));
    assert_eq!(change(&|m| m.declared.app.as_mut().unwrap().persist = crate::app::Persist::None), (15, "sdt-reject-member"), "no state, and a quota of 512 megabytes");
}

#[test]
fn an_index_name_with_a_control_character_is_refused() {
    // S12 of the scan of 2026-12-17: a tab or a newline in an index name wrote extra lines into the index file of the proxy.
    for bad in ["a\\tb", "a\\nb"] {
        assert_eq!(code(&edited("\"index\":[\"index.html\"]", &format!("\"index\":[\"{bad}\"]"))), "sdt-reject-path-segment", "{bad:?}");
    }
}

#[test]
fn rows_that_name_one_body_are_added_up_at_full_size() {
    // S1 of the scan of 2026-12-17: 2,000 rows naming one 64 MiB body are 128 GB of files in a container of a few KiB.
    let body = vec![0u8; 8];
    let mut manifest = sample();
    manifest.files.clear();
    for number in 0..2000 {
        let mut one = row(&format!("/f{number}.bin"), &body, 0, 0);
        one.bodies[0].length = 64 * B;
        one.bodies[0].block = 0;
        manifest.files.push(one);
    }
    manifest.files.push(row("/index.html", b"hello", 0, 0));
    manifest.block_count = 64;
    let text = text_of(&manifest);
    let error = read_text(&text, &context_for(&manifest), &Limits::default()).unwrap_err();
    assert_eq!((error.kind, error.code), (crate::error::Kind::TooLarge, "sdt-too-large"), "{error}");
    assert!(error.detail.contains("unpacked-bytes") && error.detail.contains("--limit unpacked-bytes="), "{error}");
    let roomy = Limits { unpacked_bytes: 200 * 1024 * 1024 * 1024, entry_bytes: 128 * B, ..Limits::default() };
    let read = read_text(&text, &context_for(&manifest), &roomy);
    assert!(read.is_ok(), "a raised cap reads the same manifest: {:?}", read.err());
}
