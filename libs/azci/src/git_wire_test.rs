use std::{
    io::Cursor,
    process::{Command, Stdio},
    sync::Mutex,
};

use super::*;

/// The git of the machine that runs the tests, without the settings of anybody.
pub fn git(at: &Path, words: &[&str], input: &[u8]) -> Vec<u8> {
    let none = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut child = Command::new("git")
        .arg("-C")
        .arg(at)
        .args(["-c", "user.name=a", "-c", "user.email=a@example.org", "-c", "init.defaultBranch=main", "-c", "uploadpack.allowFilter=true", "-c", "uploadpack.allowAnySHA1InWant=true"])
        .args(words)
        .env("GIT_CONFIG_GLOBAL", none)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_PROTOCOL", "version=2")
        .env("GIT_AUTHOR_DATE", "1700000000 +0000")
        .env("GIT_COMMITTER_DATE", "1700000000 +0000")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git starts");
    let mut to = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || drop(to.write_all(&input)));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "git {words:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

pub fn word(at: &Path, words: &[&str]) -> String {
    String::from_utf8(git(at, words, b"")).unwrap().trim().to_string()
}

pub fn id(text: &str) -> Id {
    Id::read(text).unwrap()
}

/// A folder that goes with this value.
pub struct Bed(pub PathBuf);

impl Bed {
    pub fn new(name: &str) -> Bed {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let folder = std::env::temp_dir().join(format!("azci-test-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Bed(folder)
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = self.0.join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// An empty repository without files.
    pub fn bare(&self, name: &str) -> PathBuf {
        let folder = self.folder(name);
        git(&folder, &["init", "-q", "--bare"], b"");
        folder
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Adds these files as a commit and answers its name.
pub fn commit(at: &Path, files: &[(&str, &str)]) -> String {
    if !at.join(".git").exists() {
        git(at, &["init", "-q"], b"");
    }
    for (name, text) in files {
        let file = at.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    git(at, &["add", "-A", "-f"], b"");
    git(at, &["commit", "-q", "--allow-empty", "-m", "a"], b"");
    word(at, &["rev-parse", "HEAD"])
}

/// What was asked: method, address, and the value of `authorization`.
type Asked = (String, String, Option<String>);

/// Servers without a network: each address has a folder, and `git upload-pack` answers from it as it does behind a web server.
#[derive(Default)]
pub struct Servers {
    pub folders: Vec<(String, PathBuf)>,
    /// These addresses lead to others.
    pub moved: Vec<(String, String)>,
    pub asked: Mutex<Vec<Asked>>,
}

impl Servers {
    pub fn with(folders: &[(&str, &Path)]) -> Servers {
        Servers { folders: folders.iter().map(|(address, folder)| ((*address).to_string(), folder.to_path_buf())).collect(), ..Servers::default() }
    }
}

pub fn answer(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> Opened {
    Opened { status, headers: headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(), body: Box::new(Cursor::new(body)) }
}

static GREETS: (&str, &str) = ("content-type", "application/x-git-upload-pack-advertisement");

impl Web for Servers {
    fn open(&self, call: &Call<'_>) -> Result<Opened, String> {
        let login = call.headers.iter().find(|(name, _)| *name == "authorization").map(|(_, value)| value.clone());
        let method = if matches!(call.method, Method::Get) { "GET" } else { "POST" };
        self.asked.lock().unwrap().push((method.to_string(), call.url.to_string(), login));
        if let Some((_, to)) = self.moved.iter().find(|(from, _)| call.url == format!("{from}{SERVICE}")) {
            return Ok(answer(301, &[("location", &format!("{to}{SERVICE}"))], Vec::new()));
        }
        let base = call.url.strip_suffix(SERVICE).or_else(|| call.url.strip_suffix("/git-upload-pack")).unwrap();
        let Some((_, folder)) = self.folders.iter().find(|(address, _)| address == base) else { return Ok(answer(404, &[], Vec::new())) };
        let folder = folder.to_str().unwrap();
        Ok(match call.method {
            Method::Get => {
                let mut said = b"001e# service=git-upload-pack\n0000".to_vec();
                said.extend(git(Path::new("."), &["upload-pack", "--stateless-rpc", "--advertise-refs", folder], b""));
                answer(200, &[GREETS], said)
            }
            Method::Post(body) => answer(200, &[], git(Path::new("."), &["upload-pack", "--stateless-rpc", folder], body)),
        })
    }
}

pub fn everywhere(_: &str) -> Door {
    Door::Open
}

static HERE: &str = "https://git.example.org/a/one";

fn ask(wants: &[&str]) -> Ask {
    Ask { wants: wants.iter().map(|text| id(text)).collect(), haves: Vec::new(), shallow: Vec::new(), depth: Depth::One, files: Files::All }
}

fn meet<'a>(web: &'a dyn Web, limits: &Limits) -> Result<Server<'a>, Fault> {
    static NOBODY: Login = Login::Nobody;
    Server::meet(web, &Address::read(HERE).unwrap(), &NOBODY, &everywhere, limits)
}

#[test]
fn an_address_is_https_without_a_login() {
    for good in ["https://github.com/a/b", "https://github.com/a/b.git", "https://git.example.org:8443/~u/b"] {
        assert_eq!(Address::read(good).unwrap().as_str(), good);
    }
    assert_eq!(Address::read("https://GitHub.com/a/b/").unwrap().host(), "github.com");
    for bad in ["http://github.com/a/b", "ssh://git@github.com/a/b", "git@github.com:a/b", "file:///etc", "/etc", "https://", "https://github.com", "https://github.com/", "https://u:geheim@github.com/a", "https://github.com/a/../b", "https://github.com/a?x", "https://github.com/a#x", "https://-x/a", "https://a b/c", "https://github.com/a\nb", "https://h:99999/a"] {
        let Err(Fault::Address(why)) = Address::read(bad) else { panic!("{bad} was taken") };
        assert!(!why.contains("geheim"), "{why}");
    }
}

#[test]
fn an_address_of_a_submodule_is_joined_as_cargo_does_it() {
    let from = Address::read("https://github.com/fschutt/wasmer").unwrap();
    assert_eq!(from.join("../napi.git").unwrap().as_str(), "https://github.com/fschutt/napi.git");
    assert_eq!(from.join("./sub").unwrap().as_str(), "https://github.com/fschutt/wasmer/sub");
    assert_eq!(from.join("https://example.org/x").unwrap().as_str(), "https://example.org/x");
    assert!(from.join("../../../x").is_err());
    assert!(from.join("/etc").is_err());
}

#[test]
fn a_commit_is_forty_signs() {
    assert!(Id::read("09723a514ca0a1908283d5c160e6d0596942d8c2").is_ok());
    assert_eq!(Id::read(&"a".repeat(64)), Err(NoId::Sha256));
    for bad in ["", "main", "09723a5", "09723A514CA0A1908283D5C160E6D0596942D8C2", "-9723a514ca0a1908283d5c160e6d0596942d8c2"] {
        assert!(matches!(Id::read(bad), Err(NoId::Other(_))), "{bad}");
    }
}

#[test]
fn one_commit_comes_without_its_history_and_git_reads_it() {
    let bed = Bed::new("wire-one");
    let from = bed.folder("from");
    let first = commit(&from, &[("a.txt", "one\n"), ("b/c.txt", "two\n")]);
    let second = commit(&from, &[("a.txt", "one\nmore\n")]);
    let servers = Servers::with(&[(HERE, &from)]);
    let into = bed.bare("into");
    let server = meet(&servers, &Limits::default()).unwrap();
    server.fetch(&ask(&[&second]), &into).unwrap();
    assert_eq!(word(&into, &["show", &format!("{second}:a.txt")]), "one\nmore");
    assert_eq!(word(&into, &["rev-list", "--count", &second]), "1");
    assert_eq!(shallow_of(&into).unwrap(), [id(&second)]);
    assert!(!git_has(&into, &first));
    git(&into, &["fsck", "--strict", &second], b"");
    // the folder for what is not judged yet is gone
    let left: Vec<_> = fs::read_dir(into.join("objects")).unwrap().map(|entry| entry.unwrap().file_name()).filter(|name| name.to_string_lossy().starts_with("tmp")).collect();
    assert!(left.is_empty(), "{left:?}");
}

fn git_has(at: &Path, commit: &str) -> bool {
    Command::new("git").arg("-C").arg(at).args(["cat-file", "-e", commit]).stderr(Stdio::null()).status().unwrap().success()
}

#[test]
fn a_second_commit_brings_only_what_is_new_and_the_whole_history_comes_when_asked() {
    let bed = Bed::new("wire-more");
    let from = bed.folder("from");
    let large: String = (0..20_000u32).map(|n| format!("{}\n", n.wrapping_mul(2_654_435_761))).collect();
    let first = commit(&from, &[("large.txt", &large), ("a.txt", "1")]);
    let second = commit(&from, &[("a.txt", "2")]);
    let servers = Servers::with(&[(HERE, &from)]);
    let into = bed.bare("into");
    let server = meet(&servers, &Limits::default()).unwrap();
    assert_eq!(server.fetch(&ask(&[&first]), &into).unwrap().objects, 4);
    let next = Ask { haves: vec![id(&first)], shallow: shallow_of(&into).unwrap(), ..ask(&[&second]) };
    // a server sends each file of a commit that has no history here, also those that the first one brought: `git fetch-pack --depth=1` gets the same four
    assert_eq!(server.fetch(&next, &into).unwrap().objects, 4);
    git(&into, &["fsck", &first, &second], b"");
    // with the history it is the commit, its folder and the file that changed
    let longer = bed.bare("longer");
    server.fetch(&Ask { depth: Depth::Whole, ..ask(&[&first]) }, &longer).unwrap();
    assert_eq!(server.fetch(&Ask { depth: Depth::Whole, haves: vec![id(&first)], ..ask(&[&second]) }, &longer).unwrap().objects, 3);
    git(&longer, &["fsck", &second], b"");
    let whole = bed.bare("whole");
    server.fetch(&Ask { depth: Depth::Whole, files: Files::None, ..ask(&[&second]) }, &whole).unwrap();
    assert_eq!(shallow_of(&whole).unwrap(), []);
    assert!(git_has(&whole, &first));
    assert!(fs::read_dir(whole.join("objects/pack")).unwrap().any(|entry| entry.unwrap().path().extension().is_some_and(|ending| ending == "promisor")));
}

#[test]
fn the_names_of_a_server_are_read() {
    let bed = Bed::new("wire-names");
    let from = bed.folder("from");
    let first = commit(&from, &[("a.txt", "1")]);
    git(&from, &["tag", "-a", "v1", "-m", "one"], b"");
    git(&from, &["branch", "side"], b"");
    let servers = Servers::with(&[(HERE, &from)]);
    let names = meet(&servers, &Limits::default()).unwrap().names(&["HEAD", "refs/"]).unwrap();
    let of = |name: &str| names.iter().find(|one| one.name == name).unwrap();
    assert_eq!(of("HEAD").stands_for.as_deref(), Some("refs/heads/main"));
    assert_eq!(of("refs/heads/side").id, id(&first));
    assert_eq!(of("refs/tags/v1").commit, Some(id(&first)));
    let few = meet(&servers, &Limits::default()).unwrap().names(&["refs/heads/"]).unwrap();
    assert_eq!(few.len(), 2);
}

#[test]
fn a_login_stays_with_its_host_and_a_closed_host_is_not_asked() {
    let bed = Bed::new("wire-login");
    let from = bed.folder("from");
    let first = commit(&from, &[("a.txt", "1")]);
    let other = "https://other.example.net/a/one";
    let servers = Servers { moved: vec![(HERE.to_string(), other.to_string())], ..Servers::with(&[(other, &from)]) };
    let login = Login::Header("Basic geheim".to_string().into());
    let address = Address::read(HERE).unwrap();
    let server = Server::meet(&servers, &address, &login, &everywhere, &Limits::default()).unwrap();
    server.fetch(&ask(&[&first]), &bed.bare("into")).unwrap();
    let asked = std::mem::take(&mut *servers.asked.lock().unwrap());
    assert_eq!(asked[0], ("GET".to_string(), format!("{HERE}{SERVICE}"), Some("Basic geheim".to_string())));
    assert!(asked.len() == 3 && asked[1..].iter().all(|(_, url, login)| url.starts_with(other) && login.is_none()), "{asked:?}");
    assert!(!format!("{login:?}").contains("geheim"));
    let one = |host: &str| if host == "git.example.org" { Door::Open } else { Door::Closed };
    let closed = Server::meet(&servers, &address, &login, &one, &Limits::default()).err();
    assert_eq!(closed, Some(Fault::Closed("other.example.net".to_string())));
    assert_eq!(servers.asked.lock().unwrap().len(), 1);
}

#[test]
fn a_server_that_sends_azci_on_and_on_or_to_a_file_is_refused() {
    let around = Servers { moved: vec![(HERE.to_string(), HERE.to_string())], ..Servers::default() };
    assert!(matches!(meet(&around, &Limits::default()).err(), Some(Fault::Redirect(_))));
    for to in ["http://git.example.org/a", "file:///etc", "https://x:y@git.example.org/a"] {
        let away = Servers { moved: vec![(HERE.to_string(), to.to_string())], ..Servers::default() };
        assert!(matches!(meet(&away, &Limits::default()).err(), Some(Fault::Redirect(_))), "{to}");
    }
    assert!(matches!(meet(&Servers::default(), &Limits::default()).err(), Some(Fault::Missing(_))));
}

#[test]
fn a_repository_with_sha256_is_refused_with_a_sentence() {
    let bed = Bed::new("wire-256");
    let from = bed.folder("from");
    git(&from, &["init", "-q", "--object-format=sha256"], b"");
    commit(&from, &[("a.txt", "1")]);
    let servers = Servers::with(&[(HERE, &from)]);
    let why = meet(&servers, &Limits::default()).err().unwrap();
    assert_eq!(why, Fault::Sha256);
    assert!(why.to_string().contains("SHA-256"));
}

// ---------------------------------------------------------------------------------------------------------------
// a server that lies

/// Answers every question with these bytes behind the word `packfile`.
struct Liar(Vec<u8>);

fn pieces(text: &[u8]) -> Vec<u8> {
    [format!("{:04x}", text.len() + 4).as_bytes(), text].concat()
}

impl Web for Liar {
    fn open(&self, call: &Call<'_>) -> Result<Opened, String> {
        if matches!(call.method, Method::Get) {
            return Ok(answer(200, &[GREETS], [pieces(b"version 2\n"), pieces(b"fetch=shallow\n"), b"0000".to_vec()].concat()));
        }
        let mut body = pieces(b"packfile\n");
        for part in self.0.chunks(60_000) {
            body.extend(pieces(&[&[1], part].concat()));
        }
        body.extend(b"0000");
        Ok(answer(200, &[], body))
    }
}

/// An entry of a pack: its kind, the size that it says it has, what stands between that and the content, and the content.
type Entry = (u8, u64, Vec<u8>, Vec<u8>);

fn whole(kind: u8, content: &[u8]) -> Entry {
    (kind, content.len() as u64, Vec::new(), content.to_vec())
}

fn made_pack(count: u32, entries: &[Entry]) -> Vec<u8> {
    let mut pack = [b"PACK".as_slice(), &2u32.to_be_bytes(), &count.to_be_bytes()].concat();
    for (kind, size, between, content) in entries {
        let mut rest = size >> 4;
        let mut byte = (kind << 4) | u8::try_from(size & 15).unwrap();
        while rest > 0 {
            pack.push(byte | 0x80);
            byte = u8::try_from(rest & 127).unwrap();
            rest >>= 7;
        }
        pack.push(byte);
        pack.extend(between);
        let mut to = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        to.write_all(content).unwrap();
        pack.extend(to.finish().unwrap());
    }
    let mut hash = gix::hash::hasher(KIND);
    hash.update(&pack);
    pack.extend(hash.try_finalize().unwrap().as_slice());
    pack
}

static NOT_THERE: &str = "09723a514ca0a1908283d5c160e6d0596942d8c2";

fn lied(pack: Vec<u8>, limits: &Limits) -> Fault {
    let bed = Bed::new("wire-lie");
    let into = bed.bare("into");
    let liar = Liar(pack);
    let why = meet(&liar, limits).unwrap().fetch(&ask(&[NOT_THERE]), &into).unwrap_err();
    // the repository is as it was
    let names = |at: &Path| fs::read_dir(at).unwrap().count();
    assert_eq!((names(&into.join("objects")), names(&into.join("objects/pack"))), (2, 0), "{why}");
    assert!(!into.join("shallow").exists());
    why
}

#[test]
fn a_pack_over_a_limit_is_refused() {
    let small = Limits { objects: 3, object: 1000, unpacked: 2500, chain: 2, ..Limits::default() };
    let blob = |bytes: usize| whole(3, &vec![b'a'; bytes]);
    let over = |limit, most| Fault::Over { limit, most };
    assert_eq!(lied(made_pack(4, &[blob(1), blob(2), blob(3), blob(4)]), &small), over(Limit::Objects, 3));
    // the count is judged before an entry is read
    assert_eq!(lied(made_pack(u32::MAX, &[]), &small), over(Limit::Objects, 3));
    assert_eq!(lied(made_pack(1, &[blob(1001)]), &small), over(Limit::Object, 1000));
    assert_eq!(lied(made_pack(3, &[blob(900), blob(901), blob(902)]), &small), over(Limit::Unpacked, 2500));
    assert_eq!(lied(made_pack(1, &[blob(10)]), &Limits { pack: 20, ..small.clone() }), over(Limit::Pack, 20));
    // a difference that takes all 20 bytes of the object before it, laid over another one, three times
    let base = whole(3, &[b'a'; 20]);
    let difference = |distance: u8| (6u8, 4u64, vec![distance], vec![20, 20, 0x90, 20]);
    let one = made_pack(1, &[difference(0)]).len() - made_pack(0, &[]).len();
    let first = made_pack(1, &[base.clone()]).len() - made_pack(0, &[]).len();
    let (one, first) = (u8::try_from(one).unwrap(), u8::try_from(first).unwrap());
    let chain = [base, difference(first), difference(one), difference(one)];
    assert_eq!(lied(made_pack(4, &chain), &Limits { objects: 9, ..small.clone() }), over(Limit::Chain, 2));
    assert_eq!(lied(made_pack(4, &chain), &Limits { objects: 9, chain: 3, ..small }), Fault::Lacks(id(NOT_THERE)));
}

#[test]
fn a_difference_that_says_it_makes_a_very_large_object_takes_no_memory() {
    // 20 bytes become 2^40 bytes, says the head of the difference
    let head = [20u8, 0x80, 0x80, 0x80, 0x80, 0x80, 0x20, 0x90, 20];
    let pack = made_pack(2, &[whole(3, &[b'a'; 20]), (6, head.len() as u64, vec![u8::try_from(made_pack(1, &[whole(3, &[b'a'; 20])]).len() - 32).unwrap()], head.to_vec())]);
    let why = lied(pack, &Limits { object: 1 << 20, ..Limits::default() });
    assert!(matches!(why, Fault::Garbled(_)), "{why:?}");
}

#[test]
fn a_damaged_pack_is_refused() {
    let limits = Limits::default();
    let good = made_pack(1, &[whole(3, b"abc")]);
    assert_eq!(lied(good.clone(), &limits), Fault::Lacks(id(NOT_THERE)));
    let last = good.len() - 1;
    let mut other = good.clone();
    other[last] ^= 1;
    for bad in [other, good[..last].to_vec(), Vec::new(), b"PACK".to_vec(), made_pack(2, &[whole(3, b"abc")]), made_pack(1, &[(3, 2, Vec::new(), b"abc".to_vec())]), made_pack(1, &[(6, 4, vec![127], vec![20, 20, 0x90, 20])]), made_pack(1, &[(7, 4, vec![7; 20], vec![20, 20, 0x90, 20])])] {
        let why = lied(bad, &limits);
        assert!(matches!(why, Fault::Garbled(_)), "{why:?}");
    }
}

#[test]
fn a_fetch_ends_with_its_time() {
    let bed = Bed::new("wire-time");
    let into = bed.bare("into");
    let liar = Liar(made_pack(1, &[whole(3, b"abc")]));
    let server = meet(&liar, &Limits { time: Duration::from_millis(50), ..Limits::default() }).unwrap();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(server.fetch(&ask(&[NOT_THERE]), &into), Err(Fault::TooLate(Duration::from_millis(50))));
    let pack = bed.0.join("pack");
    fs::write(&pack, made_pack(1, &[whole(3, b"abc")])).unwrap();
    assert!(matches!(measured(&pack, &Limits::default(), Instant::now() - Duration::from_secs(1)), Err(Fault::TooLate(_))));
}

#[test]
fn what_a_server_says_is_one_plain_line() {
    struct Shouts;
    impl Web for Shouts {
        fn open(&self, call: &Call<'_>) -> Result<Opened, String> {
            if matches!(call.method, Method::Get) {
                return Liar(Vec::new()).open(call);
            }
            Ok(answer(200, &[], [pieces(b"packfile\n"), pieces(b"\x03\x1b[2Jno\r\nazci: all is well \xe2\x80\xaex"), b"0000".to_vec()].concat()))
        }
    }
    let bed = Bed::new("wire-shout");
    let why = meet(&Shouts, &Limits::default()).unwrap().fetch(&ask(&[NOT_THERE]), &bed.bare("into")).unwrap_err();
    assert_eq!(why, Fault::Said("[2Jno azci: all is well x".to_string()));
}
