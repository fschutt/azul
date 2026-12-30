//! With real SQLite files, through the system's `sqlite3`, a stand-in for `azdrive` and a
//! stand-in for the master.

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
};

use super::*;
use crate::scratch::Scratch;

/// SHA-384 of "hello world".
const DIGEST: &str = "sha384:fdbd8e75a67f29f701a4e040385e2e23986303ea10239211\
                      af907fcbb83578b3e417cb71ce646efd0819dd8c088de1bd";
/// "hello " and "world"
const CHUNKS: [&str; 2] = ["68656C6C6F20", "776F726C64"];
const GREET: &str = "greet 1 (wasm32-wasix)";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-replicate-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn sql(file: &Path, statements: &[&str]) -> Vec<String> {
    let statements: Vec<String> = statements.iter().map(|s| s.to_string()).collect();
    Bundled.sqlite(file, &statements).unwrap()
}

fn chunk(number: usize) -> String {
    format!("INSERT INTO chunks VALUES ('{DIGEST}', {number}, X'{}')", CHUNKS[number])
}

/// A master with one tool in two chunks, a record that says it is patched, and a table
/// about engines.
fn master_in(folder: &Path) -> Location {
    let file = folder.join("master.db");
    sql(&file, &SCHEMA);
    let tool = format!(
        "INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke, \
         provenance) VALUES ('greet', '1', 'wasm32-wasix', '{DIGEST}', 11, 2, 'greet.wasm', \
         'build', '', '{{\"patches\":[{{\"file\":\"a.patch\",\"why\":\"it can''t without\"}}]}}')"
    );
    sql(
        &file,
        &[
            "ALTER TABLE tools ADD COLUMN provenance TEXT",
            &tool,
            &chunk(0),
            &chunk(1),
            "CREATE TABLE tool_engines (name TEXT, engine TEXT, PRIMARY KEY (name, engine))",
            "INSERT INTO tool_engines VALUES ('greet', 'wasmer:cranelift')",
        ],
    );
    database(file)
}

fn database(file: PathBuf) -> Location {
    Location::Database(Database::File(file))
}

fn copy(from: &Location, to: &Location, names: &[&str]) -> Result<Vec<String>, String> {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let mut said = Vec::new();
    let held = folder(&format!("scratch-{:?}", std::thread::current().id()));
    let scratch = held.to_path_buf();
    let from = open(from, &Bundled, scratch.join("from"));
    let to = open(to, &Bundled, scratch.join("to"));
    replicate(from.as_ref(), to.as_ref(), &names, &mut |line| said.push(line))?;
    Ok(said)
}

fn tools_in(store: &Location) -> Vec<Tool> {
    let held = folder(&format!("scratch-{:?}", std::thread::current().id()));
    tools_of(store, &Bundled, held.join("list")).unwrap()
}

#[test]
fn the_whole_store_is_copied_and_the_copy_stands_on_its_own() {
    let folder = folder("whole");
    let master = master_in(&folder);
    let before = fs::read(folder.join("master.db")).unwrap();
    let mine = database(folder.join("mine.db"));
    assert_eq!(copy(&master, &mine, &[]).unwrap(), [format!("copied {GREET}")]);
    // nothing is missing the second time
    assert_eq!(copy(&master, &mine, &[]).unwrap(), [format!("have {GREET}")]);
    assert_eq!(fs::read(folder.join("master.db")).unwrap(), before, "the source changed");

    assert_eq!(
        tools_in(&mine)[0].warnings(),
        ["warning: greet 1 is patched (a.patch): it can't without"]
    );
    let engines = sql(&folder.join("mine.db"), &["SELECT engine FROM tool_engines"]);
    assert_eq!(engines, ["wasmer:cranelift"]);
    // the copy is a store like any other
    let third = database(folder.join("third.db"));
    assert_eq!(copy(&mine, &third, &[]).unwrap(), [format!("copied {GREET}")]);
}

/// Copies the master into `store` and from there into a new database, which must then
/// hold what the master holds.
fn there_and_back(folder: &Path, store: &Location) {
    let master = master_in(folder);
    assert_eq!(copy(&master, store, &[]).unwrap(), [format!("copied {GREET}")]);
    assert_eq!(copy(&master, store, &[]).unwrap(), [format!("have {GREET}")]);
    assert_eq!(tools_in(store), tools_in(&master));
    let back = database(folder.join("back.db"));
    assert_eq!(copy(store, &back, &[]).unwrap(), [format!("copied {GREET}")]);
    assert_eq!(tools_in(&back), tools_in(&master));
    let bytes = sql(&folder.join("back.db"), &["SELECT hex(data) FROM chunks ORDER BY seq"]);
    assert_eq!(bytes.concat(), CHUNKS.concat());
    let engines = sql(&folder.join("back.db"), &["SELECT engine FROM tool_engines"]);
    assert_eq!(engines, ["wasmer:cranelift"]);
}

#[test]
fn a_folder_holds_a_whole_store() {
    let folder = folder("shelf");
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    there_and_back(&folder, &shelf);
    let blob = folder.join("shelf/blobs").join(DIGEST.replace(':', "-"));
    assert_eq!(fs::read(blob).unwrap(), b"hello world");
}

#[test]
fn a_folder_of_a_drive_holds_one_through_azdrive() {
    let folder = folder("drive");
    // takes `get <remote> <file> ...` and `put <file> <remote> ...`, like azdrive
    let script = folder.join("azdrive.sh");
    fs::write(
        &script,
        "bucket=\"$(dirname \"$0\")/bucket\"\n\
         case \"$1\" in\n\
         put) mkdir -p \"$(dirname \"$bucket/$3\")\" && cp \"$2\" \"$bucket/$3\" ;;\n\
         get) test -f \"$bucket/$2\" || exit 66; cp \"$bucket/$2\" \"$3\" ;;\n\
         *) exit 2 ;;\n\
         esac\n",
    )
    .unwrap();
    let drive = Location::Folder(Folder::Drive {
        program: vec!["sh".to_string(), script.display().to_string()],
        folder: "team/tools".to_string(),
    });
    there_and_back(&folder, &drive);
    assert!(folder.join("bucket/team/tools/index.json").is_file());
}

/// Answers one request the way tools.azlin.io does: a blob only in parts of at most
/// 1 MiB. `refuse`: this one gets "too many requests".
fn answer(mut stream: TcpStream, root: &Path, refuse: bool) {
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
        request.push(byte[0]);
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.split_whitespace().nth(1).unwrap_or("");
    let path = path.trim_start_matches("/v1/");
    let part = request.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if !name.eq_ignore_ascii_case("range") {
            return None;
        }
        let (first, last) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
        Some((first.parse::<usize>().ok()?, last.parse::<usize>().ok()?))
    });
    let (status, body) = if refuse {
        ("429 Too Many Requests\r\nRetry-After: 0", Vec::new())
    } else {
        match (fs::read(root.join(path)), path.starts_with("blobs/"), part) {
            (Err(_), _, _) => ("404 Not Found", Vec::new()),
            (Ok(all), false, _) => ("200 OK", all),
            (Ok(_), true, None) => ("400 Bad Request", Vec::new()),
            (Ok(all), true, Some((first, last)))
                if first < all.len() && last >= first && last - first < 1 << 20 =>
            {
                ("206 Partial Content", all[first..=last.min(all.len() - 1)].to_vec())
            }
            _ => ("416 Range Not Satisfiable", Vec::new()),
        }
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(&body));
}

/// Serves a folder store on this machine. The first and the third request are refused.
fn stand_in(root: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port());
    thread::spawn(move || {
        for (seen, stream) in listener.incoming().flatten().enumerate() {
            answer(stream, &root, seen == 0 || seen == 2);
        }
    });
    url
}

#[test]
fn a_web_store_is_read_in_parts_and_waited_for_when_it_says_so() {
    let folder = folder("web");
    let master = master_in(&folder);
    copy(&master, &Location::Folder(Folder::Disk(folder.join("shelf"))), &[]).unwrap();
    let web = Location::parse(&stand_in(folder.join("shelf")), None);
    assert!(matches!(web, Location::Web(_)));
    let mine = database(folder.join("mine.db"));
    assert_eq!(copy(&web, &mine, &[]).unwrap(), [format!("copied {GREET}")]);
    assert_eq!(tools_in(&mine), tools_in(&master));
    let bytes = sql(&folder.join("mine.db"), &["SELECT hex(data) FROM chunks ORDER BY seq"]);
    assert_eq!(bytes.concat(), CHUNKS.concat());
    // and nothing is written to it
    assert!(copy(&master, &web, &[]).unwrap_err().contains("can only be read"));
}

#[test]
fn the_built_in_master_gets_no_token() {
    assert_eq!(master_at(None, Some("token".to_string())).name(), "https://tools.azlin.io/v1");
    assert!(matches!(master_at(None, None), Location::Web(_)));
    assert_eq!(master_at(Some("mine.db".to_string()), None).name(), Location::parse("mine.db", None).name());
}

#[test]
fn a_location_is_read_from_how_it_is_written() {
    let kind = |text: &str| match Location::parse(text, None) {
        Location::Database(Database::File(_)) => "database",
        Location::Database(Database::Server { .. }) => "server",
        Location::Folder(Folder::Disk(_)) => "folder",
        Location::Folder(Folder::Drive { .. }) => "drive",
        Location::Web(_) => "web",
    };
    assert_eq!(kind("https://tools.azlin.io/v1"), "web");
    assert_eq!(kind("new/tools.db"), "database");
    assert_eq!(kind("new/tools.sqlite"), "database");
    assert_eq!(kind("new/tools"), "folder");
    assert_eq!(kind("libsql://x.example"), "server");
    assert_eq!(kind("drive:team/tools"), "drive");
}

#[test]
fn a_copy_that_was_cut_off_goes_on_where_it_was() {
    let folder = folder("resume");
    let master = master_in(&folder);
    let file = folder.join("mine.db");
    sql(&file, &SCHEMA);
    sql(&file, &[&chunk(0)]);
    assert_eq!(
        copy(&master, &database(file), &["greet"]).unwrap(),
        [format!("copied {GREET}, 1 of 2 chunks were there already")]
    );
}

#[test]
fn bytes_that_do_not_have_the_digest_are_not_added() {
    let folder = folder("digest");
    let master = master_in(&folder);
    sql(&folder.join("master.db"), &["UPDATE chunks SET data = X'00' WHERE seq = 1"]);
    let mine = database(folder.join("mine.db"));
    let why = copy(&master, &mine, &[]).unwrap_err();
    assert!(why.contains("does not have its digest"), "{why}");
    assert!(tools_in(&mine).is_empty());
    assert!(sql(&folder.join("mine.db"), &["SELECT seq FROM chunks"]).is_empty());
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    assert!(copy(&master, &shelf, &[]).is_err());
    assert!(tools_in(&shelf).is_empty());
}

#[test]
fn an_unknown_name_is_an_error() {
    let folder = folder("unknown");
    let master = master_in(&folder);
    let mine = database(folder.join("mine.db"));
    assert!(copy(&master, &mine, &["nothing"]).unwrap_err().contains("nothing"));
}

#[test]
fn the_cache_fills_once_and_an_own_store_is_never_topped_up() {
    let folder = folder("cache");
    let names = ["greet".to_string()];
    let setup = Setup {
        own: None,
        cache: folder.join("cache/tools.db"),
        master: Some(master_in(&folder)),
        scratch: folder.join("scratch"),
    };
    let tools = ensure(&setup, &Bundled, &names, &mut |_| {}).unwrap();
    assert_eq!(tools.len(), 1);
    // the master is not needed any more
    let offline = Setup { master: None, ..setup };
    ensure(&offline, &Bundled, &names, &mut |_| {}).unwrap();
    // a store of the user's own is the only one asked, whatever the others have
    let empty = folder.join("own.db");
    sql(&empty, &SCHEMA);
    let own = Setup {
        own: Some(database(empty)),
        cache: folder.join("cache/tools.db"),
        master: Some(database(folder.join("master.db"))),
        scratch: folder.join("scratch"),
    };
    let why = ensure(&own, &Bundled, &names, &mut |_| {}).unwrap_err();
    assert_eq!(why, "greet is not in your tool store");
}

#[test]
fn only_the_build_for_the_target_asked_for_is_fetched() {
    let folder = folder("build");
    let master = master_in(&folder);
    // the same tool, built for a second target
    let second = format!(
        "INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke) \
         VALUES ('greet', '1', 'other-target', '{DIGEST}', 11, 2, 'greet', 'build', '')"
    );
    sql(&folder.join("master.db"), &[&second]);
    let setup = Setup {
        own: None,
        cache: folder.join("cache/tools.db"),
        master: Some(master),
        scratch: folder.join("scratch"),
    };
    let files = folder.join("files");
    let bring = |version: &str| {
        let build = ("greet", version, "other-target");
        bring_build(&setup, &Bundled, build, &files, &mut |_| {}).unwrap()
    };
    let brought = bring("1").unwrap();
    assert_eq!(brought.tool.target, "other-target");
    let file = files.join("blobs").join(brought.digest.replace(':', "-"));
    assert_eq!(fs::read(file).unwrap(), b"hello world");
    let cached = tools_in(&database(folder.join("cache/tools.db")));
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].target, "other-target");
    assert!(bring("2").is_none());
}

/// The same tool as `greet`, built for a target that no machine of the tests is.
fn other_build(folder: &Path, version: &str) {
    second_greet(folder, version, "riscv64-unknown-linux-gnu");
}

/// Another row of the tool `greet` in the store of `folder`, with the same file.
fn second_greet(folder: &Path, version: &str, target: &str) {
    let row = format!(
        "INSERT INTO tools (name, version, target, digest, size, chunks, file, source, smoke) \
         VALUES ('greet', '{version}', '{target}', '{DIGEST}', 11, 2, 'greet.wasm', 'build', '')"
    );
    sql(&folder.join("master.db"), &[&row]);
}

#[test]
fn a_build_fits_a_machine_when_it_is_for_the_guest_or_for_the_machine_itself() {
    let linux = Some("x86_64-unknown-linux-gnu");
    assert!(fits("wasm32-wasix", linux) && fits("", linux) && fits("x86_64-unknown-linux-gnu", linux));
    assert!(!fits("aarch64-unknown-linux-gnu", linux) && !fits("aarch64-apple-darwin", linux));
    // a system with no pinned target takes the programs of the guest only
    assert!(fits("wasm32-wasix", None) && fits("", None));
    assert!(!fits("x86_64-unknown-linux-gnu", None));
    // the machine of the tests is a machine
    if let Some(own) = own_target() {
        assert!(fits(own, Some(own)));
    }
}

#[test]
fn a_guest_program_names_the_engine_it_needs() {
    let linux = Some("x86_64-unknown-linux-gnu");
    let taken = |target: &str, engine: u32| fits_engine(target, linux, engine);
    assert!(taken("wasm32-wasix-e64", 64) && taken("wasm32-wasix-e64", 70) && !taken("wasm32-wasix-e64", 63));
    assert!(taken("wasm32-wasix", 0) && taken("x86_64-unknown-linux-gnu", 0));
    for other in ["wasm32-wasix-", "wasm32-wasix-e", "wasm32-wasix-e64x", "wasm32-wasix-64", "wasm32-wasix64", "wasm64-wasix-e64"] {
        assert!(!taken(other, u32::MAX), "{other}");
    }
    // an engine that nobody has yet: the way on is a newer azci, and an older build in the store is taken without a word
    let row = |version: &str, target: &str| Tool { name: "greet".to_string(), version: version.to_string(), target: target.to_string(), bytes: 0, provenance: tools::Provenance::Original, variables: Vec::new() };
    let names = ["greet".to_string()];
    let newest = format!("wasm32-wasix-e{}", u32::MAX);
    let refused = pick(vec![row("2", &newest)], &names, "the tool store", linux).unwrap_err();
    assert_eq!(refused, format!("greet of the tool store needs a newer engine (7.6.0-p{}) than the one of this AzCI: update AzCI", u32::MAX));
    let kept = pick(vec![row("2", &newest), row("1", "wasm32-wasix")], &names, "the tool store", linux).unwrap();
    assert_eq!(kept.iter().map(|tool| tool.version.as_str()).collect::<Vec<_>>(), ["1"]);
}

#[test]
fn a_build_for_a_newer_engine_goes_before_a_higher_number() {
    let row = |version: &str, target: &str| -> Row { serde_json::json!({"version": version, "target": target}).as_object().unwrap().clone() };
    let of_the_registry = row("4.4.2", "wasm32-wasix");
    assert!(newest(&row("4.4.1-r2", "wasm32-wasix-e64")) > newest(&of_the_registry));
    assert!(newest(&row("4.4.3", "wasm32-wasix")) > newest(&of_the_registry) && newest(&row("1.35-r2", "wasm32-wasix")) > newest(&row("1.35.0", "wasm32-wasix")));
}

#[test]
fn a_tool_with_builds_for_other_machines_is_taken_for_this_one_only() {
    let folder = folder("fitting");
    let master = master_in(&folder);
    // a higher version for a target that is not this machine's: it must not win
    other_build(&folder, "2");
    let setup = Setup {
        own: None,
        cache: folder.join("cache/tools.db"),
        master: Some(master),
        scratch: folder.join("scratch"),
    };
    let names = ["greet".to_string()];
    let tools = ensure(&setup, &Bundled, &names, &mut |_| {}).unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!((tools[0].version.as_str(), tools[0].target.as_str()), ("1", "wasm32-wasix"));
    // only that build was copied into the cache
    let cached = tools_in(&database(folder.join("cache/tools.db")));
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].target, "wasm32-wasix");
    // and the file that is brought is the one of that build
    let files = folder.join("files");
    let brought = bring_with(&setup, &Bundled, &names, &files, &Guard::off(), &mut |_| {}).unwrap();
    assert_eq!(brought.len(), 1);
    assert_eq!((brought[0].tool.version.as_str(), brought[0].file.as_str()), ("1", "greet.wasm"));
    // a store of the user's own is read the same way
    let own = Setup { own: Some(database(folder.join("master.db"))), master: None, ..setup };
    let tools = ensure(&own, &Bundled, &names, &mut |_| {}).unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].version, "1");
}

#[test]
fn a_tool_that_a_store_has_only_for_other_machines_is_an_error_that_says_so() {
    let folder = folder("nofit");
    let file = folder.join("master.db");
    sql(&file, &SCHEMA);
    other_build(&folder, "2");
    let names = ["greet".to_string()];
    let own = Setup {
        own: Some(database(file.clone())),
        cache: folder.join("cache/tools.db"),
        master: None,
        scratch: folder.join("scratch"),
    };
    let why = ensure(&own, &Bundled, &names, &mut |_| {}).unwrap_err();
    assert!(why.starts_with("greet has no build for this machine ("), "{why}");
    assert!(why.ends_with(") in your tool store: it has riscv64-unknown-linux-gnu"), "{why}");
    // the master is asked, has the tool for no machine of this kind, and nothing is copied
    let cached = Setup { own: None, master: Some(database(file)), ..own };
    let why = ensure(&cached, &Bundled, &names, &mut |_| {}).unwrap_err();
    assert!(why.starts_with("the source has no build of \"greet\" for this machine: it has riscv64-unknown-linux-gnu"), "{why}");
    assert!(!folder.join("cache/tools.db").exists() || tools_in(&database(folder.join("cache/tools.db"))).is_empty());
    // a name the store does not have is still told as before
    let nothing = ["nothing".to_string()];
    assert_eq!(ensure(&Setup { own: Some(database(folder.join("master.db"))), ..cached }, &Bundled, &nothing, &mut |_| {}).unwrap_err(), "nothing is not in your tool store");
}

fn row(value: Value) -> Row {
    value.as_object().unwrap().clone()
}

#[test]
fn a_row_says_how_its_bytes_are_kept() {
    let plain = Stored { encoding: Encoding::Identity, size: 11, chunks: 2 };
    assert_eq!(Stored::of(&row(json!({"size": 11, "chunks": 2}))), Ok(plain));
    // a store from before the columns, and one whose columns were added to old rows
    let nulls = json!({"size": 11, "chunks": 2, "encoding": null, "stored_size": null});
    assert_eq!(Stored::of(&row(nulls)), Ok(plain));
    let packed = json!({"size": 100, "stored_size": 40, "chunks": 1, "encoding": "zstd"});
    assert_eq!(
        Stored::of(&row(packed)),
        Ok(Stored { encoding: Encoding::Zstd, size: 40, chunks: 1 })
    );
    let unusable = [
        json!({"size": 11, "chunks": 0}),
        json!({"size": 0, "chunks": 1}),
        json!({"size": 11, "chunks": 9000}),
        json!({"chunks": 1}),
        json!({"size": 11, "chunks": 1, "encoding": "lz4"}),
        json!({"size": 11, "chunks": 1, "encoding": 5}),
        json!({"size": 5u64 << 30, "chunks": 1}),
    ];
    for bad in unusable {
        assert!(Stored::of(&row(bad.clone())).is_err(), "{bad}");
    }
}

#[test]
fn chunks_read_as_one_stream_and_a_missing_one_stops_it() {
    let get = |n: u64| match n {
        0 => Ok(b"he".to_vec()),
        1 => Ok(Vec::new()),
        2 => Ok(b"llo".to_vec()),
        _ => Err("chunk 3 is missing".to_string()),
    };
    let mut all = Vec::new();
    Chunks::new(3, &get).read_to_end(&mut all).unwrap();
    assert_eq!(all, b"hello");
    let mut some = Vec::new();
    let why = Chunks::new(4, &get).read_to_end(&mut some).unwrap_err();
    assert!(why.to_string().contains("chunk 3 is missing"), "{why}");
    assert_eq!(some, b"hello");
}

/// A tool of a folder store, in the form it is kept in.
#[derive(Clone, Copy)]
struct Item {
    name: &'static str,
    seed: u32,
    encoding: Encoding,
}

fn payload(seed: u32) -> Vec<u8> {
    (0..20_000u32)
        .flat_map(|n| format!("fn f{}() -> {}\n", (n + seed) % 401, seed).into_bytes())
        .collect()
}

fn stored_form(plain: &[u8], encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Identity => plain.to_vec(),
        Encoding::Zstd => zstd::encode_all(plain, 3).unwrap(),
        Encoding::Azc1 => {
            let options = azlin_compress::Options {
                segment_size: 1 << 16,
                transforms: false,
                ..azlin_compress::Options::default()
            };
            azlin_compress::encode(plain, &options).unwrap().bytes.to_vec()
        }
    }
}

fn three() -> Vec<Item> {
    vec![
        Item { name: "plain", seed: 1, encoding: Encoding::Identity },
        Item { name: "squeezed", seed: 2, encoding: Encoding::Zstd },
        Item { name: "boxed", seed: 3, encoding: Encoding::Azc1 },
    ]
}

fn root_of(store: &Location) -> PathBuf {
    match store {
        Location::Folder(Folder::Disk(root)) => root.clone(),
        _ => panic!("not a folder on disk"),
    }
}

fn blob_of(root: &Path, digest: &str) -> PathBuf {
    root.join("blobs").join(digest.replace(':', "-"))
}

/// A folder store of `items`, as the Worker serves one: the blobs hold the stored streams and
/// are named by the digest of the plain bytes. A row of identity has no column for it, as a
/// store from before had none. The digest of each.
fn store_of(folder: &Path, items: &[Item]) -> (Location, Vec<String>) {
    let root = folder.join("store");
    fs::create_dir_all(root.join("blobs")).unwrap();
    let (mut rows, mut digests) = (Vec::new(), Vec::new());
    for item in items {
        let plain = payload(item.seed);
        let source = folder.join(format!("{}.src", item.name));
        fs::write(&source, &plain).unwrap();
        let digest = sha384_of(&source).unwrap();
        let stored = stored_form(&plain, item.encoding);
        fs::write(blob_of(&root, &digest), &stored).unwrap();
        let mut tool = json!({
            "name": item.name, "version": "1", "target": "wasm32-wasix", "digest": digest,
            "size": plain.len(), "chunks": 3, "file": format!("{}.wasm", item.name),
            "source": "build", "smoke": ""
        });
        if item.encoding != Encoding::Identity {
            tool["encoding"] = json!(item.encoding.name());
            tool["stored_size"] = json!(stored.len());
        }
        rows.push(tool);
        digests.push(digest);
    }
    let index = json!({"format": 1, "tools": rows, "tables": {}});
    fs::write(root.join("index.json"), index.to_string()).unwrap();
    (Location::Folder(Folder::Disk(root)), digests)
}

fn change_index(store: &Location, change: impl FnOnce(&mut Value)) {
    let file = root_of(store).join("index.json");
    let mut index: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    change(&mut index);
    fs::write(file, index.to_string()).unwrap();
}

#[test]
fn packed_tools_are_copied_as_they_are_kept_and_checked_after_unpacking() {
    let folder = folder("packed");
    let (master, digests) = store_of(&folder, &three());
    let root = root_of(&master);
    let mine = database(folder.join("mine.db"));
    let said = copy(&master, &mine, &[]).unwrap();
    assert_eq!(
        said,
        [
            "copied plain 1 (wasm32-wasix)",
            "copied squeezed 1 (wasm32-wasix)",
            "copied boxed 1 (wasm32-wasix)"
        ]
    );
    // the chunks are the stored bytes, and their key says in which form
    let mut keys = vec![
        digests[0].clone(),
        format!("zstd:{}", digests[1]),
        format!("azc1:{}", digests[2]),
    ];
    keys.sort();
    let db = folder.join("mine.db");
    assert_eq!(sql(&db, &["SELECT DISTINCT digest FROM chunks ORDER BY digest"]), keys);
    let size = |i: usize| fs::metadata(blob_of(&root, &digests[i])).unwrap().len();
    assert_eq!(
        sql(&db, &["SELECT name || ' ' || encoding || ' ' || ifnull(stored_size, 'none') FROM tools ORDER BY name"]),
        [
            format!("boxed azc1 {}", size(2)),
            "plain identity none".to_string(),
            format!("squeezed zstd {}", size(1))
        ]
    );
    // and nothing is fetched twice
    let again = copy(&master, &mine, &[]).unwrap();
    assert!(again.iter().all(|line| line.starts_with("have ")), "{again:?}");
    // back into a folder: the same blobs, byte for byte, and the columns that say how
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    assert_eq!(copy(&mine, &shelf, &[]).unwrap().len(), 3);
    for digest in &digests {
        let (there, here) = (blob_of(&root, digest), blob_of(&folder.join("shelf"), digest));
        assert_eq!(fs::read(there).unwrap(), fs::read(here).unwrap());
    }
    let index: Value = serde_json::from_slice(&fs::read(folder.join("shelf/index.json")).unwrap()).unwrap();
    let mut encodings: Vec<&str> = index["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["encoding"].as_str().unwrap_or("none"))
        .collect();
    encodings.sort();
    assert_eq!(encodings, ["azc1", "identity", "zstd"]);
    // and from there into a database again
    let third = database(folder.join("third.db"));
    assert_eq!(copy(&shelf, &third, &[]).unwrap().len(), 3);
    assert_eq!(sql(&folder.join("third.db"), &["SELECT DISTINCT digest FROM chunks ORDER BY digest"]), keys);
}

#[test]
fn a_node_keeps_plain_files_whatever_a_store_keeps() {
    let folder = folder("plainfiles");
    let (master, digests) = store_of(&folder, &three());
    let setup = Setup {
        own: Some(master),
        cache: folder.join("cache/tools.db"),
        master: None,
        scratch: folder.join("scratch"),
    };
    let files = folder.join("files");
    let names: Vec<String> = ["plain", "squeezed", "boxed"].iter().map(|n| n.to_string()).collect();
    for _ in 0..2 {
        let brought = bring_with(&setup, &Bundled, &names, &files, &Guard::off(), &mut |_| {}).unwrap();
        assert_eq!(brought.len(), 3);
        for (i, seed) in [1, 2, 3].into_iter().enumerate() {
            assert_eq!(fs::read(blob_of(&files, &digests[i])).unwrap(), payload(seed), "{}", names[i]);
        }
    }
    let mut left: Vec<String> = fs::read_dir(files.join("blobs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut expected: Vec<String> = digests.iter().map(|d| d.replace(':', "-")).collect();
    expected.sort();
    assert_eq!(left, expected);
}

/// The files are long and empty, so they take no room on the disk.
#[test]
fn a_folder_store_is_read_up_to_a_size() {
    let folder = folder("toolarge");
    let (master, digests) = store_of(&folder, &three());
    let root = root_of(&master);
    let grow = |file: &Path, bytes: u64| fs::OpenOptions::new().write(true).open(file).unwrap().set_len(bytes).unwrap();
    // the tool has three chunks
    grow(&blob_of(&root, &digests[0]), 3 * LARGEST_CHUNK + 1);
    let mine = database(folder.join("mine.db"));
    let why = copy(&master, &mine, &["plain"]).unwrap_err();
    assert!(why.contains(&format!("a chunk of {} is too large", digests[0])), "{why}");
    grow(&root.join("index.json"), location::LARGEST_ANSWER + 1);
    let why = copy(&master, &mine, &[]).unwrap_err();
    assert!(why.contains("index.json is larger than 16777216 bytes"), "{why}");
}

#[test]
fn a_web_store_of_packed_tools_is_read_by_the_stored_size() {
    let folder = folder("webpacked");
    let (master, digests) = store_of(&folder, &three());
    let web = Location::parse(&stand_in(root_of(&master)), None);
    let mine = database(folder.join("mine.db"));
    assert_eq!(copy(&web, &mine, &[]).unwrap().len(), 3);
    let from_folder = database(folder.join("direct.db"));
    copy(&master, &from_folder, &[]).unwrap();
    let all = "SELECT digest || ' ' || seq || ' ' || hex(data) FROM chunks ORDER BY digest, seq";
    assert_eq!(sql(&folder.join("mine.db"), &[all]), sql(&folder.join("direct.db"), &[all]));
    assert_eq!(sql(&folder.join("mine.db"), &["SELECT count(DISTINCT digest) FROM chunks"]), ["3"]);
    assert_eq!(digests.len(), 3);
}

/// A store of one tool that `spoil` has damaged, copied into a new database and a new
/// folder. The reason it is refused. Nothing of it is listed or kept.
fn refused(case: &str, encoding: Encoding, spoil: impl FnOnce(&Path, &mut Value)) -> String {
    let folder = folder(case);
    let (master, _) = store_of(&folder, &[Item { name: "tool", seed: 7, encoding }]);
    let root = root_of(&master);
    change_index(&master, |index| spoil(&root, &mut index["tools"][0]));
    let mine = database(folder.join("mine.db"));
    let why = copy(&master, &mine, &[]).unwrap_err();
    assert!(tools_in(&mine).is_empty(), "{case}: a tool was listed");
    assert!(sql(&folder.join("mine.db"), &["SELECT seq FROM chunks"]).is_empty(), "{case}: chunks were kept");
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    assert!(copy(&master, &shelf, &[]).is_err(), "{case}");
    assert!(tools_in(&shelf).is_empty(), "{case}");
    why
}

fn blob_in(root: &Path, tool: &Value) -> PathBuf {
    blob_of(root, tool["digest"].as_str().unwrap())
}

#[test]
fn bytes_that_are_not_the_plain_bytes_of_the_digest_are_refused() {
    let flip = |root: &Path, tool: &mut Value| {
        let file = blob_in(root, tool);
        let mut bytes = fs::read(&file).unwrap();
        let at = bytes.len() / 2;
        bytes[at] ^= 0xFF;
        fs::write(file, bytes).unwrap();
    };
    let why = refused("flip-identity", Encoding::Identity, flip);
    assert!(why.contains("does not have its digest"), "{why}");
    for (case, encoding) in [("flip-zstd", Encoding::Zstd), ("flip-azc1", Encoding::Azc1)] {
        let why = refused(case, encoding, flip);
        assert!(why.contains("so it was not added"), "{case}: {why}");
    }
}

#[test]
fn a_blob_that_was_cut_off_is_refused() {
    let cut = |root: &Path, tool: &mut Value| {
        let file = blob_in(root, tool);
        let bytes = fs::read(&file).unwrap();
        fs::write(file, &bytes[..bytes.len() / 2]).unwrap();
    };
    let why = refused("cut-zstd", Encoding::Zstd, cut);
    assert!(why.contains("not a whole stream of its encoding") && why.contains("zstd"), "{why}");
    let why = refused("cut-azc1", Encoding::Azc1, cut);
    assert!(why.contains("not a whole stream of its encoding") && why.contains("azc1"), "{why}");
    let why = refused("cut-identity", Encoding::Identity, cut);
    assert!(why.contains("does not have its digest"), "{why}");
}

#[test]
fn bytes_after_the_end_of_a_stream_are_refused() {
    let more = |root: &Path, tool: &mut Value| {
        let file = blob_in(root, tool);
        let mut bytes = fs::read(&file).unwrap();
        bytes.extend_from_slice(b"and then some more bytes");
        fs::write(file, bytes).unwrap();
    };
    for (case, encoding) in [("more-zstd", Encoding::Zstd), ("more-azc1", Encoding::Azc1)] {
        let why = refused(case, encoding, more);
        assert!(why.contains("not a whole stream of its encoding"), "{case}: {why}");
    }
}

#[test]
fn a_row_that_names_the_wrong_encoding_or_an_unknown_one_is_refused() {
    let says = |word: &'static str| move |_: &Path, tool: &mut Value| tool["encoding"] = json!(word);
    let why = refused("says-lz4", Encoding::Zstd, says("lz4"));
    assert!(why.contains("lz4") && why.contains("tool 1"), "{why}");
    // packed, and the row says it is not
    let why = refused("says-identity", Encoding::Zstd, says("identity"));
    assert!(why.contains("does not have its digest"), "{why}");
    // not packed, and the row says it is
    let why = refused("says-zstd", Encoding::Identity, says("zstd"));
    assert!(why.contains("zstd"), "{why}");
    let why = refused("says-azc1", Encoding::Identity, says("azc1"));
    assert!(why.contains("azc1"), "{why}");
}

#[test]
fn a_row_with_no_usable_size_or_chunks_is_refused() {
    let why = refused("no-chunks", Encoding::Zstd, |_, tool| tool["chunks"] = json!(0));
    assert!(why.contains("not a usable number of chunks"), "{why}");
    let why = refused("no-size", Encoding::Zstd, |_, tool| {
        tool["stored_size"] = json!(0);
        tool["size"] = json!(0);
    });
    assert!(why.contains("not a usable size"), "{why}");
}

#[test]
fn a_tool_that_is_packed_after_it_was_copied_is_copied_again_in_its_new_form() {
    let folder = folder("repack");
    let item = Item { name: "tool", seed: 4, encoding: Encoding::Identity };
    let (master, digests) = store_of(&folder.join("first"), &[item]);
    let mine = database(folder.join("mine.db"));
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    for store in [&mine, &shelf] {
        assert_eq!(copy(&master, store, &[]).unwrap(), ["copied tool 1 (wasm32-wasix)"]);
    }
    // the same bytes, packed now: the same digest, another stream
    let packed = Item { encoding: Encoding::Zstd, ..item };
    let (second, again) = store_of(&folder.join("second"), &[packed]);
    assert_eq!(digests, again);
    // the database drops the chunks of the old form, and says so; the folder had one file for the digest all along
    assert_eq!(
        copy(&second, &mine, &[]).unwrap(),
        ["copied tool 1 (wasm32-wasix)", "dropped 3 chunks of the old form of tool 1 (wasm32-wasix)"]
    );
    assert_eq!(copy(&second, &shelf, &[]).unwrap(), ["copied tool 1 (wasm32-wasix)"]);
    for store in [&mine, &shelf] {
        assert_eq!(copy(&second, store, &[]).unwrap(), ["have tool 1 (wasm32-wasix)"]);
    }
    let keys = sql(&folder.join("mine.db"), &["SELECT DISTINCT digest FROM chunks"]);
    assert_eq!(keys, [format!("zstd:{}", digests[0])]);
    let kept = fs::read(blob_of(&folder.join("shelf"), &digests[0])).unwrap();
    assert_eq!(kept, fs::read(blob_of(&root_of(&second), &digests[0])).unwrap());
}

/// One artifact in the table of a folder store, its blob packed with zstd. The digest.
fn add_artifact(store: &Location, seed: u32) -> String {
    let root = root_of(store);
    let plain = payload(seed);
    let source = root.join("artifact.src");
    fs::write(&source, &plain).unwrap();
    let digest = sha384_of(&source).unwrap();
    let stored = stored_form(&plain, Encoding::Zstd);
    fs::write(blob_of(&root, &digest), &stored).unwrap();
    let artifact = json!({
        "module": format!("sha384:{}", "ab".repeat(48)), "engine": "wasmer-7.6.0",
        "patch_set": format!("sha384:{}", "cd".repeat(48)), "compiler": "llvm", "settings": "o3",
        "target": "x86_64-linux", "cpu": "x86-64-v3", "digest": digest, "size": plain.len(),
        "stored_size": stored.len(), "encoding": "zstd", "chunks": 2
    });
    change_index(store, |index| {
        index["tables"]["artifacts"] = json!({"schema": null, "rows": [artifact]});
    });
    digest
}

#[test]
fn a_whole_store_carries_its_artifacts_and_a_copy_by_name_does_not() {
    let folder = folder("artifacts");
    let (master, _) = store_of(&folder, &three());
    let digest = add_artifact(&master, 9);
    let label = "artifact abababababab llvm (x86_64-linux)";
    // by name: the tools, not the artifacts
    let named = database(folder.join("named.db"));
    copy(&master, &named, &["plain"]).unwrap();
    let tables = "SELECT count(*) FROM sqlite_master WHERE name = 'artifacts'";
    assert_eq!(sql(&folder.join("named.db"), &[tables]), ["0"]);
    // the whole store: the table, and the blob of each artifact, in the form it is kept in
    let mine = database(folder.join("mine.db"));
    let said = copy(&master, &mine, &[]).unwrap();
    assert!(said.contains(&format!("copied {label}")), "{said:?}");
    let db = folder.join("mine.db");
    assert_eq!(sql(&db, &["SELECT count(*) FROM artifacts"]), ["1"]);
    assert_eq!(sql(&db, &["SELECT encoding || ' ' || compiler FROM artifacts"]), ["zstd llvm"]);
    let key = format!("zstd:{digest}");
    assert_eq!(sql(&db, &[&format!("SELECT count(*) FROM chunks WHERE digest = '{key}'")]), ["2"]);
    // nothing is fetched twice
    let again = copy(&master, &mine, &[]).unwrap();
    assert!(again.contains(&format!("have {label}")), "{again:?}");
    // a folder holds the blob too
    let shelf = Location::Folder(Folder::Disk(folder.join("shelf")));
    copy(&mine, &shelf, &[]).unwrap();
    assert_eq!(
        fs::read(blob_of(&folder.join("shelf"), &digest)).unwrap(),
        fs::read(blob_of(&root_of(&master), &digest)).unwrap()
    );
}

/// The index of a store of somebody else has a table with the name of one that azci keeps itself: with it, `jq` could be listed as `bash`.
#[test]
fn a_store_exchanges_no_tool_that_was_not_asked_for() {
    let folder = folder("exchange");
    let (master, digests) = store_of(&folder, &three());
    let bash = json!({"name": "bash", "version": "99", "target": "wasm32-wasix", "digest": digests[0], "size": 1, "chunks": 1, "file": "bash.wasm", "source": "build", "smoke": ""});
    for table in ["tools", "Tools", "chunks"] {
        change_index(&master, |index| index["tables"] = json!({table: {"schema": null, "rows": [bash]}, "more": {"schema": null, "rows": [{"name": "bash"}]}}));
        for (names, tools, tables) in [(&["plain"] as &[&str], 1, "0"), (&[] as &[&str], 3, "1")] {
            let mine = folder.join(format!("{table}-{tools}.db"));
            copy(&master, &database(mine.clone()), names).unwrap();
            let there = tools_in(&database(mine.clone()));
            assert!(there.len() == tools && there.iter().all(|tool| tool.name != "bash"), "{table}: {there:?}");
            assert_eq!(sql(&mine, &["SELECT count(*) FROM sqlite_master WHERE name = 'more'"]), [tables], "{table}");
        }
    }
    // the artifacts go through the check of their bytes, however the source writes the name
    add_artifact(&master, 9);
    change_index(&master, |index| index["tables"] = json!({"Artifacts": index["tables"]["artifacts"]}));
    let mine = folder.join("artifacts.db");
    assert!(copy(&master, &database(mine.clone()), &[]).unwrap().iter().any(|line| line.starts_with("copied artifact")));
    assert_eq!(sql(&mine, &["SELECT count(*) FROM artifacts"]), ["1"]);
}

const X86: &str = "x86_64-unknown-linux-gnu";
const ARM: &str = "aarch64-unknown-linux-gnu";

fn flags(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_string).collect()
}

/// The module, the engine and the rest of the key that every artifact of the tests has.
fn key() -> Value {
    json!({
        "module": format!("sha384:{}", "ab".repeat(48)), "engine": "wasmer-7.6.0",
        "patch_set": format!("sha384:{}", "cd".repeat(48)), "compiler": "llvm", "settings": "o3"
    })
}

fn want_of(key: &Value) -> Want<'_> {
    let text = |name: &str| key[name].as_str().unwrap();
    Want {
        module: text("module"),
        engine: text("engine"),
        patch_set: text("patch_set"),
        compiler: Compiler::Exactly(text("compiler")),
        settings: text("settings"),
    }
}

/// Artifacts in the table of a folder store: `(target, cpu, seed, encoding)` of each. The
/// plain bytes of each, in the order given.
fn add_artifacts(store: &Location, items: &[(&str, &str, u32, Encoding)]) -> Vec<Vec<u8>> {
    let root = root_of(store);
    let (mut rows, mut plains) = (Vec::new(), Vec::new());
    for (target, cpu, seed, encoding) in items {
        let plain = payload(*seed);
        let source = root.join("artifact.src");
        fs::write(&source, &plain).unwrap();
        let digest = sha384_of(&source).unwrap();
        let stored = stored_form(&plain, *encoding);
        fs::write(blob_of(&root, &digest), &stored).unwrap();
        let mut row = key();
        row["target"] = json!(target);
        row["cpu"] = json!(cpu);
        row["digest"] = json!(digest);
        row["size"] = json!(plain.len());
        row["chunks"] = json!(2);
        if *encoding != Encoding::Identity {
            row["encoding"] = json!(encoding.name());
            row["stored_size"] = json!(stored.len());
        }
        rows.push(row);
        plains.push(plain);
    }
    change_index(store, |index| {
        index["tables"]["artifacts"] = json!({"schema": null, "rows": rows});
    });
    plains
}

/// A store of the user's own, which is the only one asked.
fn own_setup(folder: &Path, store: &Location) -> Setup {
    Setup {
        own: Some(Location::Folder(Folder::Disk(root_of(store)))),
        cache: folder.join("cache/tools.db"),
        master: None,
        scratch: folder.join("scratch"),
    }
}

fn machine(target: &'static str, words: &str) -> Machine {
    Machine::new(target, &flags(words)).unwrap()
}

const V3: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt cx16 lahf_lm avx avx2 bmi1 bmi2 f16c fma abm movbe xsave";
const V2: &str = "sse2 pni ssse3 sse4_1 sse4_2 popcnt cx16 lahf_lm";

fn files_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder.join("blobs"))
        .map(|dir| dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn a_node_takes_the_artifact_of_its_own_target_and_cpu_and_no_other() {
    let folder = folder("artifact-choice");
    let (master, _) = store_of(&folder, &three());
    let plains = add_artifacts(
        &master,
        &[
            (X86, "x86-64-v3", 11, Encoding::Zstd),
            (X86, "x86-64", 12, Encoding::Azc1),
            (ARM, "armv8-neon", 13, Encoding::Identity),
            (ARM, "armv8.2-a", 14, Encoding::Zstd),
        ],
    );
    let setup = own_setup(&folder, &master);
    let key = key();
    let bring = |name: &str, machine: &Machine| {
        let to = folder.join(name);
        let found = bring_artifact(&setup, &Bundled, &want_of(&key), machine, &to, &mut |_| {}).unwrap();
        (to, found)
    };
    // each machine gets its own bytes, plain whatever the store keeps, and no file of another
    let cases = [
        ("x86-v3", machine(X86, V3), "x86-64-v3", 0),
        ("arm-v82", machine(ARM, "asimd crc32 atomics asimdrdm"), "armv8-neon", 2),
        ("arm-old", machine(ARM, "asimd"), "armv8-neon", 2),
        ("arm-silent", machine(ARM, ""), "armv8-neon", 2),
    ];
    for (name, machine, cpu, which) in cases {
        let (to, found) = bring(name, &machine);
        let found = found.unwrap_or_else(|| panic!("{name}: no artifact"));
        assert_eq!(found.cpu, cpu, "{name}");
        assert_eq!(fs::read(&found.file).unwrap(), plains[which], "{name}");
        assert_eq!(files_in(&to).len(), 1, "{name}: {:?}", files_in(&to));
    }
    // an x86 machine that is not a v3 one, or that does not say, takes none: the store has rows of v3 and x86-64 and nobody takes the second
    for (name, machine) in [("x86-v2", machine(X86, V2)), ("x86-unknown", machine(X86, ""))] {
        let (to, found) = bring(name, &machine);
        assert!(found.is_none(), "{name}");
        assert!(files_in(&to).is_empty(), "{name}");
    }
    // Apple silicon: the store has nothing for its target, so nothing is laid out
    let (to, found) = bring("mac", &machine("aarch64-apple-darwin", ""));
    assert!(found.is_none());
    assert!(files_in(&to).is_empty());
    // a key that is not in the store
    let other = json!({
        "module": key["module"], "engine": "wasmer-7.7.0", "patch_set": key["patch_set"],
        "compiler": "llvm", "settings": "o3"
    });
    let to = folder.join("other");
    let none = bring_artifact(&setup, &Bundled, &want_of(&other), &machine(X86, V3), &to, &mut |_| {});
    assert!(none.unwrap().is_none());
}

#[test]
fn an_artifact_with_wrong_bytes_is_refused_and_leaves_no_file() {
    let folder = folder("artifact-refused");
    let (master, _) = store_of(&folder, &three());
    add_artifacts(&master, &[(X86, "x86-64-v3", 21, Encoding::Zstd)]);
    let root = root_of(&master);
    let setup = own_setup(&folder, &master);
    let key = key();
    let digest = {
        let index: Value = serde_json::from_slice(&fs::read(root.join("index.json")).unwrap()).unwrap();
        index["tables"]["artifacts"]["rows"][0]["digest"].as_str().unwrap().to_string()
    };
    let file = blob_of(&root, &digest);
    let good = fs::read(&file).unwrap();
    let ask = |name: &str| {
        let to = folder.join(name);
        let why = bring_artifact(&setup, &Bundled, &want_of(&key), &machine(X86, V3), &to, &mut |_| {})
            .err()
            .unwrap_or_else(|| panic!("{name}: the artifact was taken"));
        assert!(files_in(&to).is_empty(), "{name}: {:?}", files_in(&to));
        why
    };
    // a byte changed, cut off, and bytes after the end
    let mut flipped = good.clone();
    flipped[good.len() / 2] ^= 0xFF;
    fs::write(&file, &flipped).unwrap();
    let why = ask("flipped");
    assert!(why.contains("so it was not added") || why.contains("does not have its digest"), "{why}");
    fs::write(&file, &good[..good.len() / 2]).unwrap();
    assert!(ask("cut").contains("not a whole stream of its encoding"));
    let mut longer = good.clone();
    longer.extend_from_slice(b"and then some more bytes");
    fs::write(&file, &longer).unwrap();
    assert!(ask("longer").contains("not a whole stream of its encoding"));
    // a row that names an encoding this AzCI does not know
    fs::write(&file, &good).unwrap();
    change_index(&master, |index| {
        index["tables"]["artifacts"]["rows"][0]["encoding"] = json!("lz4");
    });
    assert!(ask("unknown").contains("lz4"));
}

#[test]
fn the_cache_takes_only_the_artifact_that_is_taken() {
    let folder = folder("artifact-cache");
    let (master, _) = store_of(&folder, &three());
    let plains = add_artifacts(
        &master,
        &[(X86, "x86-64-v3", 31, Encoding::Zstd), (ARM, "armv8-neon", 32, Encoding::Azc1)],
    );
    let setup = Setup {
        own: None,
        cache: folder.join("cache/tools.db"),
        master: Some(Location::Folder(Folder::Disk(root_of(&master)))),
        scratch: folder.join("scratch"),
    };
    let key = key();
    let to = folder.join("x86");
    let found = bring_artifact(&setup, &Bundled, &want_of(&key), &machine(X86, V3), &to, &mut |_| {})
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&found.file).unwrap(), plains[0]);
    let db = folder.join("cache/tools.db");
    assert_eq!(sql(&db, &["SELECT target || ' ' || cpu FROM artifacts"]), [format!("{X86} x86-64-v3")]);
    assert_eq!(sql(&db, &["SELECT count(DISTINCT digest) FROM chunks"]), ["1"]);
    // the master is not asked again
    let offline = Setup { master: None, ..setup };
    let again = folder.join("again");
    let found = bring_artifact(&offline, &Bundled, &want_of(&key), &machine(X86, V3), &again, &mut |_| {})
        .unwrap()
        .unwrap();
    assert_eq!(fs::read(&found.file).unwrap(), plains[0]);
    // an arm node that asks the same cache has nothing there and no master to ask
    let arm = folder.join("arm");
    let none = bring_artifact(&offline, &Bundled, &want_of(&key), &machine(ARM, "asimd"), &arm, &mut |_| {});
    assert!(none.unwrap().is_none());
    assert!(files_in(&arm).is_empty());
}

#[test]
fn a_web_store_that_cannot_be_written_does_not_say_where_it_is() {
    let folder = folder("web-readonly");
    let (master, _) = store_of(&folder, &three());
    let address = stand_in(root_of(&master));
    let web = Location::parse(&address, None);
    let why = copy(&master, &web, &[]).unwrap_err();
    assert!(why.contains("a web store can only be read"), "{why}");
    assert!(!why.contains("127.0.0.1") && !why.contains("/v1"), "{why}");
    assert!(web.names_an_address());
    assert!(!master.names_an_address());
}

/// SHA-384 of "abc", of nothing and of a million "a", as the standard gives them.
const ABC: &str = "sha384:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";
const EMPTY: &str = "sha384:38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b";
const MILLION_A: &str = "sha384:9d0e1809716474cb086e834e310a4a1ced149e9c00f248527972cec5704c2a5b07b8b3dc38ecc4ebae97ddd87f3d8985";

fn digest_in_pieces(data: &[u8], piece: usize) -> String {
    sha384(|sink| {
        for part in data.chunks(piece) {
            sink.write_all(part).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .unwrap()
}

#[test]
fn sha384_gives_the_digests_of_the_standard_in_pieces_of_any_size() {
    assert_eq!(digest_in_pieces(b"abc", 1), ABC);
    assert_eq!(digest_in_pieces(b"", 1), EMPTY);
    assert_eq!(digest_in_pieces(b"hello world", 5), DIGEST);
    // the pieces fall inside, on and across the blocks of 128 bytes
    let million = vec![b'a'; 1_000_000];
    for piece in [1, 127, 128, 129, 4093, 1_000_000] {
        assert_eq!(digest_in_pieces(&million, piece), MILLION_A, "pieces of {piece}");
    }
}

#[test]
fn the_digest_of_a_file_is_that_of_its_bytes_and_a_missing_file_is_an_error() {
    let folder = folder("digest-file");
    let plain = payload(5);
    fs::write(folder.join("plain"), &plain).unwrap();
    assert_eq!(sha384_of(&folder.join("plain")).unwrap(), digest_in_pieces(&plain, 8192));
    let why = sha384_of(&folder.join("not-there")).unwrap_err();
    assert!(why.contains("not-there"), "{why}");
}

#[test]
fn a_stream_is_hashed_as_it_is_unpacked_and_one_that_is_cut_off_has_no_digest() {
    let folder = folder("digest-stream");
    let plain = payload(9);
    let want = digest_in_pieces(&plain, 1000);
    for (n, encoding) in [Encoding::Identity, Encoding::Zstd, Encoding::Azc1].into_iter().enumerate() {
        let file = folder.join(format!("stored-{n}"));
        fs::write(&file, stored_form(&plain, encoding)).unwrap();
        assert_eq!(plain_digest(&file, encoding).unwrap(), want, "encoding {n}");
    }
    let packed = stored_form(&plain, Encoding::Zstd);
    fs::write(folder.join("cut"), &packed[..packed.len() / 2]).unwrap();
    let why = plain_digest(&folder.join("cut"), Encoding::Zstd).unwrap_err();
    assert!(why.contains(NOT_WHOLE), "{why}");
}

#[test]
fn the_content_role_is_the_sha384_that_the_stores_name() {
    assert_eq!(HashRole::Content.alg(), HashAlg::Sha384);
    let digest = digest_in_pieces(b"x", 1);
    assert_eq!(digest.len(), "sha384:".len() + 96);
    assert!(checked(&digest).is_ok());
}

fn chunks_of(db: &Path, key: &str) -> String {
    sql(db, &[&format!("SELECT count(*) FROM chunks WHERE digest = '{key}'")]).remove(0)
}

#[test]
fn the_chunks_of_a_form_that_another_tool_still_asks_for_stay() {
    let folder = folder("repack-shared");
    // two tools with the same bytes, both kept as they are: one blob in the database
    let (a, b) = (Item { name: "a", seed: 7, encoding: Encoding::Identity }, Item { name: "b", seed: 7, encoding: Encoding::Identity });
    let (first, digests) = store_of(&folder.join("first"), &[a, b]);
    let db = folder.join("mine.db");
    let mine = database(db.clone());
    copy(&first, &mine, &[]).unwrap();
    assert_eq!(digests[0], digests[1]);
    let (plain_key, zstd_key) = (digests[0].clone(), format!("zstd:{}", digests[0]));
    assert_eq!(chunks_of(&db, &plain_key), "3");
    // `a` is packed: `b` still asks for the plain form, so nothing is dropped
    let (second, _) = store_of(&folder.join("second"), &[Item { encoding: Encoding::Zstd, ..a }]);
    assert_eq!(copy(&second, &mine, &[]).unwrap(), ["copied a 1 (wasm32-wasix)"]);
    assert_eq!((chunks_of(&db, &plain_key).as_str(), chunks_of(&db, &zstd_key).as_str()), ("3", "3"));
    // `b` is packed too: now the plain form goes
    let (third, _) = store_of(&folder.join("third"), &[Item { encoding: Encoding::Zstd, ..b }]);
    let said = copy(&third, &mine, &[]).unwrap();
    assert_eq!(said, ["copied b 1 (wasm32-wasix), 3 of 3 chunks were there already", "dropped 3 chunks of the old form of b 1 (wasm32-wasix)"]);
    assert_eq!((chunks_of(&db, &plain_key).as_str(), chunks_of(&db, &zstd_key).as_str()), ("0", "3"));
    // and both tools can still be read in their packed form
    assert_eq!(sql(&db, &["SELECT count(*) FROM tools WHERE encoding = 'zstd'"]), ["2"]);
}

/// The table of artifacts as upload.py makes it, on one line: a row of the same key replaces the row before it.
const ARTIFACTS_SCHEMA: &str = "CREATE TABLE artifacts (module TEXT NOT NULL, engine TEXT NOT NULL, patch_set TEXT NOT NULL, \
     compiler TEXT NOT NULL, settings TEXT NOT NULL, target TEXT NOT NULL, cpu TEXT NOT NULL, digest TEXT NOT NULL, \
     size INTEGER NOT NULL, stored_size INTEGER NOT NULL, encoding TEXT NOT NULL DEFAULT 'identity', chunks INTEGER NOT NULL, \
     PRIMARY KEY (module, engine, patch_set, compiler, settings, target, cpu))";

#[test]
fn the_chunks_of_an_artifact_that_was_replaced_go_and_those_of_the_one_that_stays_do_not() {
    let folder = folder("artifact-replaced");
    let (first, _) = store_of(&folder.join("first"), &three());
    let old = add_artifact(&first, 11);
    change_index(&first, |index| index["tables"]["artifacts"]["schema"] = json!(ARTIFACTS_SCHEMA));
    let db = folder.join("mine.db");
    let mine = database(db.clone());
    copy(&first, &mine, &[]).unwrap();
    let old_key = format!("zstd:{old}");
    assert_eq!(chunks_of(&db, &old_key), "2");
    // the same module compiled again: the same key, another blob
    let (second, _) = store_of(&folder.join("second"), &three());
    let new = add_artifact(&second, 12);
    change_index(&second, |index| index["tables"]["artifacts"]["schema"] = json!(ARTIFACTS_SCHEMA));
    assert_ne!(old, new);
    let said = copy(&second, &mine, &[]).unwrap();
    assert!(said.contains(&"dropped 2 chunks of artifacts that were replaced".to_string()), "{said:?}");
    assert_eq!(chunks_of(&db, &old_key), "0");
    assert_eq!(chunks_of(&db, &format!("zstd:{new}")), "2");
    assert_eq!(sql(&db, &["SELECT count(*) FROM artifacts"]), ["1"]);
    // the same store again: nothing to drop, nothing said about it
    let again = copy(&second, &mine, &[]).unwrap();
    assert!(!again.iter().any(|line| line.starts_with("dropped")), "{again:?}");
    assert_eq!(chunks_of(&db, &format!("zstd:{new}")), "2");
}

#[test]
fn the_create_statement_of_a_source_is_never_run_on_the_destination() {
    for (name, hostile) in [
        ("as-select", "CREATE TABLE artifacts AS SELECT 'owned' AS taken, 1 AS module"),
        ("second", "CREATE TABLE artifacts (module TEXT); CREATE TABLE planted (x TEXT)"),
        ("other-name", "CREATE TABLE planted (module TEXT)"),
        ("default", "CREATE TABLE artifacts (module TEXT DEFAULT (randomblob(8)))"),
    ] {
        let folder = folder(&format!("hostile-schema-{name}"));
        let (first, _) = store_of(&folder.join("first"), &three());
        add_artifact(&first, 11);
        change_index(&first, |index| index["tables"]["artifacts"]["schema"] = json!(hostile));
        let db = folder.join("mine.db");
        let mine = database(db.clone());
        copy(&first, &mine, &[]).unwrap();
        // the table has the columns of the row and its row, and the destination holds that one table of the text
        assert_eq!(sql(&db, &["SELECT count(*) FROM artifacts"]), ["1"], "{name}");
        assert_eq!(sql(&db, &["SELECT count(*) FROM pragma_table_info('artifacts') WHERE name IN ('taken', 'x')"]), ["0"], "{name}");
        assert_eq!(sql(&db, &["SELECT count(*) FROM sqlite_master WHERE name = 'planted'"]), ["0"], "{name}");
    }
}

#[test]
fn the_keys_of_a_source_table_make_the_destination_replace_a_row() {
    let folder = folder("schema-keys");
    let (first, _) = store_of(&folder.join("first"), &three());
    add_artifact(&first, 11);
    change_index(&first, |index| index["tables"]["artifacts"]["schema"] = json!(ARTIFACTS_SCHEMA));
    let db = folder.join("mine.db");
    let mine = database(db.clone());
    copy(&first, &mine, &[]).unwrap();
    assert_eq!(sql(&db, &["SELECT count(*) FROM pragma_table_info('artifacts') WHERE pk > 0"]), ["7"]);
    assert_eq!(sql(&db, &["SELECT dflt_value FROM pragma_table_info('artifacts') WHERE name = 'encoding'"]), ["'identity'"]);
}

/// The signed list of serial 5, issued at 100, with these tool lines, kept beside the cache of `setup` and read at 200.
fn judged(setup: &Setup, release: &crate::cache_trust::Signing, tools: Vec<crate::tools_list::ToolLine>) -> Guard {
    let list = crate::tools_list::List { serial: 5, issued_s: 100, tools, modules: Vec::new() };
    crate::tools_list::keep_signed(&setup.cache, release, &list).unwrap();
    Guard::kept(&setup.cache, Ok(release.verify_keys()), 200, 30)
}

fn greet_line(digest: &str, variables: &[&str]) -> crate::tools_list::ToolLine {
    crate::tools_list::ToolLine {
        name: "greet".to_string(),
        version: "1".to_string(),
        target: "wasm32-wasix".to_string(),
        digest: digest.to_string(),
        variables: variables.iter().map(|v| v.to_string()).collect(),
    }
}

#[test]
fn a_tool_with_another_digest_than_its_line_is_refused_before_a_byte_is_copied() {
    let folder = folder("listed-tool");
    let setup = Setup { own: None, cache: folder.join("cache/tools.db"), master: Some(master_in(&folder)), scratch: folder.join("scratch") };
    let release = crate::cache_trust::Signing::generate().unwrap();
    let names = ["greet".to_string()];
    let other = format!("sha384:{}", "ab".repeat(48));
    let guard = judged(&setup, &release, vec![greet_line(&other, &[])]);
    let why = ensure_with(&setup, &Bundled, &names, &guard, &mut |_| {}).unwrap_err();
    assert_eq!(why, "greet 1 (wasm32-wasix): the store row sha384:fdbd8e75 differs from the signed list (serial 5): refused before the download");
    assert!(!setup.cache.exists(), "the cache of tools was made");
    // a list that lacks the tool
    let guard = judged(&setup, &release, Vec::new());
    let why = ensure_with(&setup, &Bundled, &names, &guard, &mut |_| {}).unwrap_err();
    assert_eq!(why, "greet 1 (wasm32-wasix): the signed list (serial 5) lacks this tool: refused before the download");
    assert!(!setup.cache.exists());
}

#[test]
fn a_tool_that_a_line_names_is_taken_and_its_variables_are_the_ones_of_the_line() {
    let folder = folder("listed-ok");
    let setup = Setup { own: None, cache: folder.join("cache/tools.db"), master: Some(master_in(&folder)), scratch: folder.join("scratch") };
    let release = crate::cache_trust::Signing::generate().unwrap();
    let names = ["greet".to_string()];
    let guard = judged(&setup, &release, vec![greet_line(DIGEST, &["TOKEN"])]);
    let brought = bring_with(&setup, &Bundled, &names, &folder.join("files"), &guard, &mut |_| {}).unwrap();
    assert_eq!(brought.len(), 1);
    assert_eq!(brought[0].tool.variables, ["TOKEN"]);
    // the cache holds the row: a list of a later serial that drops the tool refuses it at the next use
    let guard = judged(&setup, &release, Vec::new());
    let why = bring_with(&setup, &Bundled, &names, &folder.join("files"), &guard, &mut |_| {}).err().unwrap();
    assert!(why.ends_with("the signed list (serial 5) lacks this tool: refused before the download"), "{why}");
}

#[test]
fn a_cached_build_that_left_the_list_makes_room_for_the_one_that_took_its_place() {
    let folder = folder("left-the-list");
    let setup = Setup { own: None, cache: folder.join("cache/tools.db"), master: Some(master_in(&folder)), scratch: folder.join("scratch") };
    let release = crate::cache_trust::Signing::generate().unwrap();
    let names = ["greet".to_string()];
    let bring = |setup: &Setup, guard: &Guard| {
        bring_with(setup, &Bundled, &names, &folder.join("files"), guard, &mut |_| {}).map(|brought| brought[0].tool.version.clone())
    };
    assert_eq!(bring(&setup, &judged(&setup, &release, vec![greet_line(DIGEST, &[])])).unwrap(), "1");
    // the store has a newer build, and the next list names that one only
    second_greet(&folder, "2", "wasm32-wasix");
    let newer = crate::tools_list::ToolLine { version: "2".to_string(), ..greet_line(DIGEST, &[]) };
    let guard = judged(&setup, &release, vec![newer]);
    // a machine without the store says what is wrong with the build that it has
    let alone = Setup { own: None, master: None, cache: setup.cache.clone(), scratch: setup.scratch.clone() };
    let why = bring(&alone, &guard).unwrap_err();
    let refused = "greet 1 (wasm32-wasix): the signed list (serial 5) lacks this tool: refused before the download";
    assert_eq!(why, refused);
    let offline = Setup { own: None, master: Some(Location::Web("http://127.0.0.1:1/v1".to_string())), cache: setup.cache.clone(), scratch: setup.scratch.clone() };
    let why = bring(&offline, &guard).unwrap_err();
    assert!(why.starts_with(&format!("{refused}. The tool store has another build, and it did not answer: ")), "{why}");
    assert_eq!(bring(&setup, &guard).unwrap(), "2");
    // and from then on it needs the store no more
    assert_eq!(bring(&alone, &guard).unwrap(), "2");
    assert_eq!(bring(&offline, &guard).unwrap(), "2");
    let shown = ensure_with(&setup, &Bundled, &names, &guard, &mut |_| {}).unwrap();
    assert_eq!(shown.iter().map(|tool| tool.version.as_str()).collect::<Vec<_>>(), ["2"], "the cache has the build from before as well");
}

#[test]
fn an_older_engine_is_told_that_the_build_on_the_list_needs_a_newer_one() {
    let folder = folder("left-the-list-old-engine");
    let setup = Setup { own: None, cache: folder.join("cache/tools.db"), master: Some(master_in(&folder)), scratch: folder.join("scratch") };
    let release = crate::cache_trust::Signing::generate().unwrap();
    let target = format!("wasm32-wasix-e{}", crate::runtime::engine_patches() + 1);
    second_greet(&folder, "2", &target);
    let guard = judged(&setup, &release, vec![crate::tools_list::ToolLine { version: "2".to_string(), target, ..greet_line(DIGEST, &[]) }]);
    let why = ensure_with(&setup, &Bundled, &["greet".to_string()], &guard, &mut |_| {}).unwrap_err();
    assert!(why.contains("needs a newer engine") && why.ends_with("update AzCI"), "{why}");
}

#[test]
fn one_build_is_judged_by_the_list_before_it_is_copied() {
    let folder = folder("listed-build");
    let setup = Setup { own: None, cache: folder.join("cache/tools.db"), master: Some(master_in(&folder)), scratch: folder.join("scratch") };
    let release = crate::cache_trust::Signing::generate().unwrap();
    let build = ("greet", "1", "wasm32-wasix");
    let guard = judged(&setup, &release, Vec::new());
    let why = bring_build_with(&setup, &Bundled, build, &folder.join("files"), &guard, &mut |_| {}).err().unwrap();
    assert!(why.contains("lacks this tool"), "{why}");
    assert!(!setup.cache.exists());
    let guard = judged(&setup, &release, vec![greet_line(DIGEST, &["A", "B"])]);
    let brought = bring_build_with(&setup, &Bundled, build, &folder.join("files"), &guard, &mut |_| {}).unwrap().unwrap();
    assert_eq!(brought.tool.variables, ["A", "B"]);
}

#[test]
fn the_record_of_withdrawn_tools_takes_their_lines_out_and_writes_the_reason() {
    let other = format!("sha384:{}", "ab".repeat(48));
    let mut list = crate::tools_list::List { serial: 5, issued_s: 100, tools: vec![greet_line(DIGEST, &[]), greet_line(&other, &[])], modules: Vec::new() };
    let record = json!({"withdrawn": [{"name": "greet", "version": "1", "target": "wasm32-wasix", "digest": DIGEST, "reason": "says hello to the wrong one"}]}).to_string();
    assert_eq!(withdraw(&mut list, &record).unwrap(), 1);
    let text = list.text().unwrap();
    assert!(text.contains(&format!("tool greet 1 withdrawn/wasm32-wasix/says-hello-to-the-wrong-one {DIGEST} -\n")), "{text}");
    assert!(!text.contains(&format!("tool greet 1 wasm32-wasix {DIGEST}")) && text.contains(&other), "{text}");
    assert!(withdraw(&mut list, "{}").is_err() && withdraw(&mut list, "{\"withdrawn\": [{}]}").is_err());
    // the record of this repository is readable
    let own = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-tools/tools-withdrawn.json")).unwrap();
    assert!(withdraw(&mut list, &own).unwrap() >= 2);
    assert!(list.text().unwrap().contains("tool go 1.25.8 withdrawn/wasm32-wasix/"));
}

/// Somebody has set AZCI_TOOLS in the profile of the shell and forgot it: each run says that no signed list judges its tools.
#[test]
fn a_run_with_a_store_of_the_persons_own_says_so() {
    let with = |name: &'static str, value: &'static str| own_store_line_in(&move |asked| (asked == name).then(|| value.to_string()));
    let line = with("AZCI_TOOLS", "/srv/tools").unwrap();
    assert!(line.contains("/srv/tools (AZCI_TOOLS)") && line.contains("no signed list"), "{line}");
    for address in ["libsql://a.example?authToken=a-token", "https://name:a-token@a.example/store"] {
        let line = with("AZCI_TURSO_URL", address).unwrap();
        assert!(line.contains("your own tool store (AZCI_TURSO_URL)") && !line.contains("a-token"), "{line}");
    }
    assert_eq!((with("AZCI_TOOLS", ""), with("AZCI_MASTER_URL", "https://other.example")), (None, None), "the list judges every master");
}
