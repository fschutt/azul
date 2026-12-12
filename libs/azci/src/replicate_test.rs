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

/// SHA-384 of "hello world".
const DIGEST: &str = "sha384:fdbd8e75a67f29f701a4e040385e2e23986303ea10239211\
                      af907fcbb83578b3e417cb71ce646efd0819dd8c088de1bd";
/// "hello " and "world"
const CHUNKS: [&str; 2] = ["68656C6C6F20", "776F726C64"];
const GREET: &str = "greet 1 (wasm32-wasix)";

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-replicate-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn sql(file: &Path, statements: &[&str]) -> Vec<String> {
    let statements: Vec<String> = statements.iter().map(|s| s.to_string()).collect();
    Programs.sqlite(file, &statements).unwrap()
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
    let scratch = folder("scratch").join(format!("{:?}", std::thread::current().id()));
    let from = open(from, &Programs, scratch.join("from"));
    let to = open(to, &Programs, scratch.join("to"));
    replicate(from.as_ref(), to.as_ref(), &names, &mut |line| said.push(line))?;
    Ok(said)
}

fn tools_in(store: &Location) -> Vec<Tool> {
    tools_of(store, &Programs, folder("scratch").join("list")).unwrap()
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
    // takes `get <remote> <file> …` and `put <file> <remote> …`, like azdrive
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
    let tools = ensure(&setup, &Programs, &names, &mut |_| {}).unwrap();
    assert_eq!(tools.len(), 1);
    // the master is not needed any more
    let offline = Setup { master: None, ..setup };
    ensure(&offline, &Programs, &names, &mut |_| {}).unwrap();
    // a store of the user's own is the only one asked, whatever the others have
    let empty = folder.join("own.db");
    sql(&empty, &SCHEMA);
    let own = Setup {
        own: Some(database(empty)),
        cache: folder.join("cache/tools.db"),
        master: Some(database(folder.join("master.db"))),
        scratch: folder.join("scratch"),
    };
    let why = ensure(&own, &Programs, &names, &mut |_| {}).unwrap_err();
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
        bring_build(&setup, &Programs, build, &files, &mut |_| {}).unwrap()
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
