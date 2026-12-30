//! A server that was off takes from the others. The other one is a real state folder that answers with the code that answers over a link ([`Other`]), or one that a
//! stranger has taken over and that says what the test says ([`Bent`]).

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use azlin_mesh::{
    files::{ask_sheet, sheet_in, Came as Answer, Finished, Getting, NoSource, Source, Step, Unfinished},
    record::Reply,
    Id,
};
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    clock::Clock,
    fixtures::{container, in_network, keyset, link_of, server_at, signed_list, Keyset, HOST, SITE},
    mayhave::Peer,
    peers::{joined::Joined, shares},
    plan::{Mode, Plan, Rollout},
    records::generate_control_key,
    serverlist,
};

const NOW: u64 = 1_800_000_000;

/// A question that a server was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The name of the server.
    pub of: String,
    pub words: String,
    pub wait: Duration,
}

/// What was asked, in its order. Several servers can have one together.
pub(crate) type Log = Arc<Mutex<Vec<Asked>>>;

/// Another server of the network. It answers out of its own state folder as it does over a link: `peers::shares` says what the one that asks may have, and its files
/// lie on the shelf of the network. Only the link itself is left out.
pub(crate) struct Other {
    name: String,
    id: String,
    joined: Joined,
    /// The one that asks.
    from: Id,
    pub log: Log,
    /// The pieces of files that it still gives before its link breaks.
    pub left: AtomicUsize,
    /// The pieces that it gave.
    pub gave: AtomicUsize,
    /// The most bytes that a file may have, for each one that was fetched.
    pub most: Mutex<Vec<u64>>,
}

impl Other {
    /// The server of the state folder `store`, as the server `asker` reaches it a moment after the two have compared their lists.
    pub fn of(store: &Store, asker: &Store) -> Other {
        let other = Other::just_started(store, asker);
        let question = serverlist::kept(asker, other.joined.net.network()).unwrap().question();
        assert!(matches!(other.joined.net.kept().answer(&other.from, &question), Some(("same", _))), "both hold one list");
        other
    }

    /// The same before any other server has said which list it has.
    pub fn just_started(store: &Store, asker: &Store) -> Other {
        let list = serverlist::mine(store).unwrap().unwrap();
        let own = list.members.iter().find(|member| member.link == link_of(store)).unwrap();
        let clock: Clock = Arc::new(|| NOW);
        Other {
            name: own.name.clone(),
            id: own.id.clone(),
            joined: Joined::of(store, &list.network, &clock).unwrap(),
            from: link_of(asker),
            log: Log::default(),
            left: AtomicUsize::new(usize::MAX),
            gave: AtomicUsize::new(0),
            most: Mutex::default(),
        }
    }

    /// Its questions stand in `log` too, with the ones of other servers.
    pub fn with(mut self, log: &Log) -> Other {
        self.log = Arc::clone(log);
        self
    }

    /// The questions since the last call.
    pub fn asked(&self) -> Vec<String> {
        words_of(&self.log)
    }

    fn mesh(&self, question: &[u8]) -> Reply {
        let (first, body) = self.joined.net.answer(&self.from, question).unwrap();
        Reply { first: first.as_bytes().to_vec(), body, end: Vec::new() }
    }
}

/// The words of the questions in `log`, which is empty then.
pub(crate) fn words_of(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap()).into_iter().map(|asked| asked.words).collect()
}

/// How many of `asked` are for a signed file.
fn files_of(asked: &[String]) -> usize {
    asked.iter().filter(|words| words.starts_with("file ")).count()
}

impl Partner for Other {
    fn name(&self) -> &str {
        &self.name
    }

    fn id(&self) -> &str {
        &self.id
    }

    fn ask(&self, words: &str, most: u64, wait: Duration) -> Result<Zeroizing<Vec<u8>>, NotGiven> {
        self.log.lock().unwrap().push(Asked { of: self.name.clone(), words: words.to_string(), wait });
        let (first, body) = self.joined.shares.answer(&self.joined.net, &self.from, &words.split(' ').collect::<Vec<_>>());
        assert!(body.len() as u64 <= most, "{words}: a longer answer ends a link");
        match first {
            first if first == shares::OK => Ok(body),
            first if first == shares::NONE => Err(NotGiven::NotThere),
            first if first == shares::WAIT => Err(NotGiven::Later),
            first => Err(NotGiven::NoAnswer(first.to_string())),
        }
    }

    fn fetch(&self, id: &Digest, to: &Path, most: u64, _deadline: Instant) -> Result<(), NotFetched> {
        self.most.lock().unwrap().push(most);
        let leave = |why| NotFetched::From(vec![(self.name.clone(), why)]);
        let sheet = sheet_in(id, &self.mesh(&ask_sheet(id))).map_err(leave)?;
        if sheet.size() > most {
            return Err(NotFetched::TooLarge { size: sheet.size(), most });
        }
        let getting = Arc::new(Getting::new(sheet, to, &self.from).map_err(|error| NotFetched::Disk(to.to_path_buf(), error))?);
        let mut source = Source::new(Arc::clone(&getting));
        let mut came = Answer::Nothing;
        loop {
            came = match source.next(came).map_err(|error| getting.disk(error))? {
                Step::Ask(words) => {
                    if String::from_utf8_lossy(&words).contains(" piece ") {
                        if self.left.load(Ordering::SeqCst) == 0 {
                            return Err(leave(NoSource::Late));
                        }
                        self.left.fetch_sub(1, Ordering::SeqCst);
                        self.gave.fetch_add(1, Ordering::SeqCst);
                    }
                    Answer::Reply(self.mesh(&words))
                }
                Step::Wait(_) => Answer::Nothing,
                Step::Whole => break,
                Step::Leave(why) => return Err(leave(why)),
            };
        }
        match getting.finish() {
            Ok(Finished::Safe | Finished::NotSafe(..)) => Ok(()),
            Err(Unfinished::Disk(path, error)) => Err(NotFetched::Disk(path, error)),
            Err(Unfinished::Missing { pieces }) => panic!("{pieces} pieces are missing of a whole file"),
        }
    }
}

type Answers<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, NotGiven>;
type Files<'a> = &'a dyn Fn(&Digest, &Path, u64) -> Result<(), NotFetched>;

/// The server `a` in the hands of a stranger, or at the end of a bad link: the test says what it answers and what comes of its files.
struct Bent<'a> {
    answers: Answers<'a>,
    files: Files<'a>,
    asked: RefCell<Vec<String>>,
}

impl<'a> Bent<'a> {
    fn new(answers: Answers<'a>, files: Files<'a>) -> Bent<'a> {
        Bent { answers, files, asked: RefCell::default() }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.take()
    }
}

impl Partner for Bent<'_> {
    fn name(&self) -> &str {
        "a"
    }

    fn id(&self) -> &str {
        "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a"
    }

    fn ask(&self, words: &str, most: u64, _wait: Duration) -> Result<Zeroizing<Vec<u8>>, NotGiven> {
        self.asked.borrow_mut().push(words.to_string());
        let answer = (self.answers)(words)?;
        assert!(answer.len() as u64 <= most, "{words}: a longer answer ends a link");
        Ok(Zeroizing::new(answer))
    }

    fn fetch(&self, id: &Digest, to: &Path, most: u64, _deadline: Instant) -> Result<(), NotFetched> {
        (self.files)(id, to, most)
    }
}

fn cut<T>() -> Result<T, NotGiven> {
    Err(NotGiven::NoAnswer("the line is cut".to_string()))
}

fn no_file(_: &Digest, _: &Path, _: u64) -> Result<(), NotFetched> {
    Err(NotFetched::From(vec![("a".to_string(), NoSource::HasNot)]))
}

/// What `other` answers, for a server that says the truth in all but one thing.
fn truth(other: &Other, words: &str) -> Result<Vec<u8>, NotGiven> {
    other.ask(words, u64::MAX, Duration::ZERO).map(|answer| answer.to_vec())
}

fn true_file(other: &Other, id: &Digest, to: &Path, most: u64) -> Result<(), NotFetched> {
    other.fetch(id, to, most, Instant::now())
}

/// One look of `store` at `partners`.
pub(crate) fn look_with(store: &Store, limits: &Limits, partners: &[&dyn Partner], now: u64) -> Vec<String> {
    let own = crate::control::proxy_fingerprint(store).unwrap();
    let list = serverlist::mine(store).unwrap().unwrap();
    Takes { store, limits, list: &list, own: &own, partners, each: LOOK_TIME }.look(now, &mut |_| ())
}

fn look(store: &Store, partners: &[&dyn Partner], now: u64) -> Vec<String> {
    look_with(store, &Limits::default(), partners, now)
}

/// The servers `names`, in the network `main` of the owner whose key it gives.
pub(crate) fn servers<const N: usize>(dir: &TempDir, names: [&str; N]) -> ([Store; N], SigningKeys) {
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let stores = names.map(|name| Store::new(dir.path().join(name)));
    let named: Vec<(&str, &Store)> = names.into_iter().zip(&stores).collect();
    in_network("main", 1, &owner, &named);
    (stores, owner)
}

/// The owner takes `store` out of its network. What it was told about its sites stays in its folder.
pub(crate) fn leaves(store: &Store, owner: &SigningKeys) {
    let list = serverlist::mine(store).unwrap().unwrap();
    let out = serverlist::ServerList { serial: list.serial + 1, members: Vec::new(), ..list };
    let taken = serverlist::accept(store, &signed_list(&out, owner)).unwrap();
    assert!(matches!(taken, serverlist::Taken::Out { .. }), "{taken:?}");
}

/// The owner takes `store` out of its network and puts it into `network`, whose list has the serial `serial` then and no other server.
pub(crate) fn moves_to(store: &Store, network: &str, serial: u64, owner: &SigningKeys) {
    leaves(store, owner);
    in_network(network, serial, owner, &[("a", &crate::store::rooms::again(store).unwrap())]);
}

/// Puts version `version` of the test site, signed by `keys`, on `proxy`.
pub(crate) fn deploy(dir: &TempDir, proxy: &Store, keys: &Keyset, version: u64, front: &[u8]) {
    let site = proxy.ensure_site(HOST).unwrap();
    let (bytes, _) = container(keys, SITE, version, &[("index.html", front)]);
    let path = dir.path().join(format!("push-{version}.sdt"));
    fs::write(&path, bytes).unwrap();
    crate::push::accept(&site, &Limits::default(), NOW, &path, crate::push::Put::AsSet).unwrap();
}

/// What `proxy` tells the server `asker`, which is in the same network.
pub(crate) fn live_text(proxy: &Store, asker: &Store) -> String {
    let list = serverlist::mine(proxy).unwrap().unwrap();
    let peer = Peer::of(proxy, &list, &link_of(asker), NOW).unwrap();
    peer.live_text()
}

/// The text of the owner that the site is one of the network `main`.
pub(crate) fn on_network(keys: &Keyset, owner: &SigningKeys, change: impl FnOnce(&mut netsite::NetworkSite)) -> String {
    let mut site = netsite::NetworkSite { network: "main".to_string(), origin: crate::fixtures::ORIGIN, list: 1, host: HOST.to_string(), publisher: keys.owner.publisher(), mode: Mode::Staged, closed: false, approval: None, start: None, gone: false, issued: NOW };
    change(&mut site);
    netsite::sign(&site, owner, NOW, &mut OsRng).unwrap()
}

/// The owner put the site on the network, and these servers know it.
fn on_main(stores: &[&Store], keys: &Keyset, owner: &SigningKeys, mode: Mode) {
    let text = on_network(keys, owner, |site| site.mode = mode);
    for store in stores {
        netsite::accept(store, &text, NOW).unwrap();
    }
}

/// Servers with one site in the mode staged, version 1 live on all; the publisher and the owner.
fn staged<const N: usize>(dir: &TempDir, names: [&str; N]) -> ([Store; N], Keyset, SigningKeys) {
    let (stores, owner) = servers(dir, names);
    let keys = keyset();
    for store in &stores {
        deploy(dir, store, &keys, 1, b"<h1>one</h1>");
        set_plan(store, |plan| plan.mode = Mode::Staged);
    }
    (stores, keys, owner)
}

fn set_plan(proxy: &Store, change: impl FnOnce(&mut Plan)) {
    Plan::update(&proxy.site(HOST).unwrap(), |plan| {
        change(plan);
        Ok(())
    })
    .unwrap();
}

fn plan_of(proxy: &Store) -> Plan {
    Plan::load(&proxy.site(HOST).unwrap()).unwrap()
}

fn live(proxy: &Store) -> Option<u64> {
    live_of(&proxy.site(HOST).unwrap()).map(|(version, _)| version)
}

fn root_of(proxy: &Store, version: u64) -> [u8; 32] {
    let name = proxy.site(HOST).unwrap().versions().into_iter().find(|name| name.starts_with(&format!("{version:020}-"))).unwrap();
    unhex::<32>(name.split_once('-').unwrap().1).unwrap()
}

/// Version 2 reaches `a` alone and is live there, as a rollout record for `a` makes it.
fn two_is_live_on_a(dir: &TempDir, a: &Store, keys: &Keyset) -> [u8; 32] {
    deploy(dir, a, keys, 2, b"<h1>two</h1>");
    let two = root_of(a, 2);
    set_plan(a, |plan| plan.rollout = Some(Rollout { new: two, old: None, percent: 100, issued: NOW }));
    let site = a.site(HOST).unwrap();
    let name = site.version_dir(&two).unwrap().file_name().unwrap().to_string_lossy().to_string();
    site.set_current(&name).unwrap();
    two
}

/// The owner lets `percent` of the visitors see the version `new`, for the network `main`.
fn release(new: [u8; 32], old: Option<[u8; 32]>, percent: u8, issued: u64) -> released::Release {
    released::Release { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: HOST.to_string(), new, old, percent, database: released::Database::NotOnAFile, issued }
}

fn signed(release: &released::Release, by: &SigningKeys) -> String {
    released::sign(release, by, NOW, &mut OsRng).unwrap()
}

/// `b` as it is when it joins: in the signed list, with no site.
fn without_the_site(b: &Store) {
    crate::control::remove_site(b, HOST, NOW, NOW - 100).unwrap();
    assert!(b.site_names().is_empty());
}

/// The files that lie where files come in.
fn incoming(proxy: &Store) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(proxy.site(HOST).unwrap().incoming_dir()).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn a_server_that_was_off_takes_the_newer_live_version_from_its_peer() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], owner) = servers(&dir, ["a", "b"]);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    // b was off: the deploy of version 2 reached a only.
    deploy(&dir, &a, &keys, 2, b"<h1>two</h1>");
    assert_eq!(live_text(&a, &b), "", "the owner gave the site to each of the two alone");
    on_main(&[&a, &b], &keys, &owner, Mode::Auto);
    assert!(live_text(&a, &b).contains(&format!("{HOST} 2\n")));
    let of_a = Other::of(&a, &b);
    let lines = look(&b, &[&of_a], NOW);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with(&format!("{HOST}: version 2 taken from a")), "{lines:?}");
    assert_eq!(live(&b), Some(2));
    assert!(incoming(&b).is_empty(), "the file is not kept twice");
    // b kept the signed file too, so a third server could take it from b.
    assert!(live_text(&b, &a).contains(&format!("{HOST} 2\n")));
    // Up to date: the next look asks for the list and takes nothing.
    of_a.asked();
    assert!(look(&b, &[&of_a], NOW).is_empty());
    assert_eq!(of_a.asked(), ["live", "sites", "pauses", "releases"]);
}

#[test]
fn a_file_of_another_publisher_is_refused_as_a_push_is() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], owner) = servers(&dir, ["a", "b"]);
    let mine = keyset();
    deploy(&dir, &b, &mine, 1, b"<h1>mine</h1>");
    deploy(&dir, &a, &keyset(), 5, b"<h1>stranger</h1>");
    on_main(&[&a, &b], &mine, &owner, Mode::Auto);
    let lines = look(&b, &[&Other::of(&a, &b)], NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 5 of a refused") && lines[0].contains("pinned"), "{lines:?}");
    assert_eq!(live(&b), Some(1), "the site keeps its version");
}

/// The other server is in the hands of a stranger: it names a version, settings, deploy keys and a certificate of a site that the owner did not put on this network. `b` has a site of
/// that name, from the network in which it was before.
#[test]
fn nothing_is_taken_for_a_site_that_is_not_of_the_network() {
    let dir = TempDir::new("azproxy-takes");
    let ([_, b], owner) = servers(&dir, ["a", "b"]);
    let keys = keyset();
    leaves(&b, &owner);
    let before = in_network("before", 1, &owner, &[("b", &b)]);
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    certificates(&b);
    let of_before = on_network(&keys, &owner, |site| (site.network, site.mode) = (before.network.clone(), Mode::Auto));
    netsite::apply(&b, &of_before, NOW).unwrap();
    leaves(&b, &owner);
    let (a, c) = (Store::new(dir.path().join("a")), Store::new(dir.path().join("c")));
    in_network("main", 7, &owner, &[("a", &a), ("b", &b), ("c", &c)]);
    let said = format!("{HOST} 7\naccess {HOST} 00\ndeploys {HOST} 00\ncert {HOST} 00 {}\n", NOW + 90 * 86_400);
    let answers = |words: &str| if words == "live" { Ok(said.clone().into_bytes()) } else { cut() };
    let bent = Bent::new(&answers, &no_file);
    assert_eq!(look(&b, &[&bent], NOW), Vec::<String>::new());
    assert_eq!((bent.asked(), live(&b)), (["live", "sites", "pauses", "releases"].map(str::to_string).to_vec(), Some(1)));
    // A name that is here without a word of any network is no other case.
    b.ensure_site("alone.example.org").unwrap();
    let answers = |words: &str| if words == "live" { Ok(b"alone.example.org 7\n".to_vec()) } else { cut() };
    let bent = Bent::new(&answers, &no_file);
    assert!(look(&b, &[&bent], NOW).is_empty() && files_of(&bent.asked()) == 0);
}

#[test]
fn a_version_that_waits_for_a_rollout_is_fetched_once() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], owner) = servers(&dir, ["a", "b"]);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &a, &keys, 2, b"<h1>two</h1>");
    on_main(&[&a, &b], &keys, &owner, Mode::Staged);
    set_plan(&b, |plan| plan.mode = Mode::Staged);
    let of_a = Other::of(&a, &b);
    let first = look(&b, &[&of_a], NOW);
    assert!(first.len() == 1 && first[0].contains("version 2 taken from a"), "{first:?}");
    assert_eq!(live(&b), Some(1), "the mode staged keeps the new version until a rollout names it");
    assert!(look(&b, &[&of_a], NOW).is_empty() && look(&b, &[&of_a], NOW).is_empty(), "nothing more to say about a version that is kept");
    assert_eq!((files_of(&of_a.asked()), of_a.most.lock().unwrap().len()), (1, 1), "the file is fetched once, not at every look");
}

/// A member that a stranger took over says it has a new version, sends slowly, and ends with a file of its own when the owner has removed the
/// site: without a pin the first publisher that comes would own the site.
#[test]
fn a_site_that_is_removed_while_its_file_is_on_the_way_stays_removed() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], owner) = servers(&dir, ["a", "b"]);
    let mine = keyset();
    deploy(&dir, &b, &mine, 1, b"<h1>mine</h1>");
    deploy(&dir, &a, &keyset(), 5, b"<h1>stranger</h1>");
    on_main(&[&a, &b], &mine, &owner, Mode::Auto);
    let (site, of_a) = (b.site(HOST).unwrap(), Other::of(&a, &b));
    let (removed, away) = (dir.path().join("removed"), dir.path().join("away"));
    let is_file = |words: &str| words.starts_with("file ");
    // The file has come, and the site is gone.
    let files = |id: &Digest, to: &Path, most: u64| {
        let came = true_file(&of_a, id, to, most);
        fs::rename(site.root(), &removed).unwrap();
        came
    };
    let lines = look(&b, &[&Bent::new(&|words| truth(&of_a, words), &files)], NOW);
    assert!(lines.len() == 1 && lines[0].contains("was taken away while the file was on its way"), "{lines:?}");
    assert!(!site.root().exists(), "no folder is made for a site that is gone");
    // The site goes while the other server says which file it is.
    fs::rename(&removed, site.root()).unwrap();
    let answers = |words: &str| {
        if is_file(words) {
            fs::rename(site.root(), &removed).unwrap();
        }
        truth(&of_a, words)
    };
    let lines = look(&b, &[&Bent::new(&answers, &|_, _, _| panic!("there is no place for a file"))], NOW);
    assert!(lines.len() == 1 && lines[0].contains("did not come: the site was taken away"), "{lines:?}");
    assert!(!site.root().exists(), "nor for one that has not begun to come");
    // Removed and made again, empty: it has no pin yet, and a peer is not the one who says whose it is.
    fs::rename(&removed, site.root()).unwrap();
    let answers = |words: &str| {
        if is_file(words) {
            fs::rename(site.root(), &away).unwrap();
            site.ensure().unwrap();
        }
        truth(&of_a, words)
    };
    let lines = look(&b, &[&Bent::new(&answers, &|id, to, most| true_file(&of_a, id, to, most))], NOW);
    assert!(lines.len() == 1 && lines[0].contains("made again"), "{lines:?}");
    assert!(live_of(&site).is_none() && crate::status::load_publisher(&site).unwrap().is_none(), "nothing is live and nobody is pinned");
}

/// A peer says each of its lines a thousand times and gives nothing of what it names.
#[test]
fn a_peer_is_asked_once_for_what_it_names_a_thousand_times() {
    let dir = TempDir::new("azproxy-takes");
    let ([_, b], owner) = servers(&dir, ["a", "b"]);
    let keys = keyset();
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    on_main(&[&b], &keys, &owner, Mode::Auto);
    certificates(&b);
    let again = |line: String| Ok(line.repeat(1_000).into_bytes());
    for (live, question) in [(format!("{HOST} 7\n"), "file"), (format!("access {HOST} 00\n"), "access"), (format!("deploys {HOST} 00\n"), "deploys"), (format!("cert {HOST} 00 {}\n", NOW + 90 * 86_400), "certificate")] {
        let answers = |words: &str| if words == "live" { again(live.clone()) } else { cut() };
        let bent = Bent::new(&answers, &no_file);
        let lines = look(&b, &[&bent], NOW);
        let asked: Vec<String> = bent.asked().into_iter().filter(|words| words.contains(HOST)).collect();
        assert!(asked.len() == 1 && asked[0].starts_with(&format!("{question} {HOST}")) && lines.len() <= 1, "{question}: {} questions, {} lines", asked.len(), lines.len());
    }
    for (list, line) in [("sites", format!("{HOST} {}\n", NOW + 5)), ("pauses", format!("{HOST} {NOW}\n")), ("releases", format!("{HOST} {NOW} -\n"))] {
        let answers = |words: &str| match words {
            "live" => Ok(Vec::new()),
            words if words == list => again(line.clone()),
            _ => cut(),
        };
        let bent = Bent::new(&answers, &no_file);
        assert!(look(&b, &[&bent], NOW).is_empty(), "{list}");
        assert_eq!(bent.asked().iter().filter(|words| words.contains(HOST)).count(), 1, "{list}");
    }
}

/// Looks come every full minute or so: the site that has the first turn is not always the same one.
#[test]
fn each_site_has_the_first_turn_in_some_look() {
    for sites in [2usize, 3, 10, 60] {
        let first: std::collections::BTreeSet<usize> = (0..2_000).map(|look| turn(NOW + look * 60) % sites).collect();
        assert_eq!(first.len(), sites);
    }
}

/// The peer says that a site has settings (who may see it), and they do not come: its version is not taken, or a page that is for some would be
/// open to all. The peer names them after the version here, and each look begins at another line.
#[test]
fn a_version_is_not_taken_while_the_settings_of_its_site_do_not_come() {
    let dir = TempDir::new("azproxy-takes");
    let ([_, b], owner) = servers(&dir, ["a", "b"]);
    let keys = keyset();
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    on_main(&[&b], &keys, &owner, Mode::Auto);
    let answers = |words: &str| match words {
        "live" => Ok(format!("{HOST} 7\naccess {HOST} 00\n").into_bytes()),
        "releases" => Ok(format!("{HOST} {NOW} -\n").into_bytes()),
        "pauses" => Ok(Vec::new()),
        _ => cut(),
    };
    for turn in 0..12 {
        let bent = Bent::new(&answers, &no_file);
        let lines = look(&b, &[&bent], NOW + turn * 60);
        assert!(lines.len() == 1 && lines[0].contains("did not answer"), "{lines:?}");
        assert_eq!(bent.asked(), ["live", "sites", &format!("access {HOST}"), "pauses", "releases"], "neither the version nor the release");
    }
}

#[test]
fn a_server_that_was_off_shows_what_the_owner_released_on_the_network() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    let two = two_is_live_on_a(&dir, &a, &keys);
    released::apply(&a, &signed(&release(two, None, 100, NOW), &owner), NOW).unwrap();
    let of_a = Other::of(&a, &b);
    let lines = look(&b, &[&of_a], NOW);
    assert!(lines.len() == 3 && lines[0].contains("release of site.example.org") && lines[1].contains("version 2 taken from a") && lines[2].contains("is followed"), "{lines:?}");
    assert_eq!(plan_of(&b).rollout.map(|rollout| (rollout.new, rollout.percent, rollout.issued)), Some((two, 100, NOW)), "the loop of the site makes it live now");
    // Nothing more is asked for: neither the file nor the release.
    of_a.asked();
    assert!(look(&b, &[&of_a], NOW).is_empty());
    assert_eq!(of_a.asked(), ["live", "sites", "pauses", "releases"]);
}

#[test]
fn a_server_that_was_off_hears_of_a_pause_and_of_its_end() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], _, owner) = staged(&dir, ["a", "b"]);
    let say = |store: &Store, paused: bool, issued: u64| {
        let word = crate::pause::Pause { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: HOST.to_string(), paused, issued };
        crate::pause::accept(store, &crate::pause::sign(&word, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    };
    let of_a = Other::of(&a, &b);
    let look = || look(&b, &[&of_a], NOW);
    say(&a, true, NOW - 10);
    let lines = look();
    assert!(lines.len() == 1 && lines[0].contains("is paused") && lines[0].contains("heard from a"), "{lines:?}");
    assert_eq!(crate::pause::since(&b, HOST), Some(NOW - 10));
    assert!(look().is_empty(), "nothing new");
    say(&a, false, NOW - 5);
    assert!(look()[0].contains("goes on") && crate::pause::since(&b, HOST).is_none());
    // b hears something later from the owner himself: what a still has does not take it back
    say(&b, true, NOW - 1);
    assert!(look().is_empty() && crate::pause::since(&b, HOST).is_some());
}

/// `azproxy deploy --percent 100 --proxy a`: the owner tries a version on one server. The others fetch it and show nothing of it.
#[test]
fn a_version_that_the_owner_tries_on_one_server_stays_there() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    two_is_live_on_a(&dir, &a, &keys);
    on_main(&[&a, &b], &keys, &owner, Mode::Staged);
    let lines = look(&b, &[&Other::of(&a, &b)], NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 2 taken from a"), "{lines:?}");
    assert_eq!((plan_of(&b).rollout, live(&b)), (None, Some(1)));
}

/// The site was released while it lived on a file, and the owner gave `a` the address of a database after that.
#[test]
fn a_release_from_before_the_address_starts_no_new_server_on_a_file() {
    use released::Database;
    for (address, says) in [(None, Database::OnAFile), (Some(crate::fixtures::database_of_an_app()), Database::NotOnAFile)] {
        let dir = TempDir::new("azproxy-takes");
        let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
        let two = two_is_live_on_a(&dir, &a, &keys);
        let release = released::Release { database: Database::OnAFile, ..release(two, None, 100, NOW) };
        released::apply(&a, &signed(&release, &owner), NOW).unwrap();
        if let Some(address) = &address {
            crate::relay::store::save_config(&a.site(HOST).unwrap().relay_dir(), address).unwrap();
        }
        let lines = look(&b, &[&Other::of(&a, &b)], NOW);
        assert!(lines.iter().any(|line| line.contains("release of site.example.org")), "{lines:?}");
        // The order of the owner comes over in both cases: a server that lives on a file already goes by it.
        assert_eq!(released::held(&b, HOST), Some(release));
        assert_eq!(released::database_of(&b, HOST), says);
    }
}

/// A member that a stranger took over writes a release of its own into its folder.
#[test]
fn a_member_cannot_release_anything_itself() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, _) = staged(&dir, ["a", "b"]);
    let two = two_is_live_on_a(&dir, &a, &keys);
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    fs::create_dir_all(released::dir(&a)).unwrap();
    fs::write(released::dir(&a).join(format!("{HOST}.txt")), signed(&release(two, None, 100, NOW), &stranger)).unwrap();
    let lines = look(&b, &[&Other::of(&a, &b)], NOW);
    assert!(lines.iter().any(|line| line.contains("releases of a that are refused: 1") && line.contains("does not verify")), "{lines:?}");
    assert_eq!(plan_of(&b).rollout, None);
    assert!(released::held(&b, HOST).is_none());
}

/// A member that a stranger took over names one site in line after line, with a time that no release can have, and answers with nothing or with
/// an old text: it is asked once in a look, and the log has one line.
#[test]
fn a_peer_is_asked_for_a_release_once_in_a_look_and_refusals_are_one_line() {
    let dir = TempDir::new("azproxy-takes");
    let ([_, b], _, _) = staged(&dir, ["a", "b"]);
    for (text, said) in [(None, 0), (Some("nothing that is signed\n"), 1)] {
        let answers = |words: &str| match words {
            "live" => Ok(Vec::new()),
            "releases" => Ok((0..200).map(|at| format!("{HOST} {} -\n", u64::MAX - at)).collect::<String>().into_bytes()),
            words if words.starts_with("release ") => text.map_or_else(cut, |text| Ok(text.as_bytes().to_vec())),
            _ => cut(),
        };
        let bent = Bent::new(&answers, &no_file);
        let lines = look(&b, &[&bent], NOW);
        assert_eq!((bent.asked().iter().filter(|words| words.starts_with("release ")).count(), lines.len()), (1, said), "{lines:?}");
        assert!(lines.iter().all(|line| line.starts_with("releases of a that are refused: 1. site.example.org: ")), "{lines:?}");
    }
}

/// The owner removed the site on the network while `a` was off, and makes it again: `a` still has the release and the version of before.
#[test]
fn a_site_that_is_made_again_does_not_get_the_release_from_before_its_removal() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    let two = two_is_live_on_a(&dir, &a, &keys);
    released::apply(&a, &signed(&release(two, None, 100, NOW), &owner), NOW).unwrap();
    released::forget(&b, HOST, NOW + 60).unwrap();
    on_main(&[&a, &b], &keys, &owner, Mode::Staged);
    let of_a = Other::of(&a, &b);
    let lines = look(&b, &[&of_a], NOW + 100);
    assert!(lines.len() == 1 && lines[0].contains("version 2 taken from a"), "{lines:?}");
    assert!(released::held(&b, HOST).is_none() && plan_of(&b).rollout.is_none(), "it waits for the owner");
    // What the owner releases after that is followed.
    released::apply(&a, &signed(&release(two, None, 100, NOW + 90), &owner), NOW + 90).unwrap();
    assert!(look(&b, &[&of_a], NOW + 100).iter().any(|line| line.contains("is followed")));
}

/// The owner released version 2 and took it back. One server does not say so (a stranger has it), another one does: a server that was off never
/// shows version 2, whoever is asked first.
#[test]
fn a_version_that_was_taken_back_is_not_shown_while_the_other_peers_are_still_to_be_asked() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b, c], keys, owner) = staged(&dir, ["a", "b", "c"]);
    let one = root_of(&a, 1);
    let two = two_is_live_on_a(&dir, &a, &keys);
    deploy(&dir, &c, &keys, 2, b"<h1>two</h1>");
    released::apply(&a, &signed(&release(two, Some(one), 100, NOW), &owner), NOW).unwrap();
    released::apply(&c, &signed(&release(two, Some(one), 0, NOW + 1), &owner), NOW).unwrap();
    let log = Log::default();
    let (of_a, of_c) = (Other::of(&a, &b).with(&log), Other::of(&c, &b).with(&log));
    let lines = look(&b, &[&of_a, &of_c], NOW);
    assert_eq!(released::held(&b, HOST).map(|held| (held.percent, held.issued)), Some((0, NOW + 1)));
    assert!(!lines.iter().any(|line| line.contains("is followed (100 of 100")), "version 2 was never followed: {lines:?}");
    let asked = log.lock().unwrap().clone();
    let last_release = asked.iter().rposition(|asked| asked.words.starts_with("release")).unwrap();
    let first_file = asked.iter().position(|asked| asked.words.starts_with("file "));
    assert_eq!(asked[last_release].of, "c");
    assert!(first_file.is_none_or(|file| last_release < file), "every word comes before the first file: {asked:?}");
    assert!(plan_of(&b).rollout.is_none_or(|rollout| rollout.percent == 0 || rollout.new == one));
}

/// The owner took version 2 back. `b` still takes every version at once, for it did not hear that the site is staged, and a server in the hands
/// of a stranger says that version 2 is live.
#[test]
fn a_version_that_the_owner_took_back_is_not_taken_in_the_mode_auto_either() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    set_plan(&b, |plan| plan.mode = Mode::Auto);
    let one = root_of(&a, 1);
    let two = two_is_live_on_a(&dir, &a, &keys);
    on_main(&[&a, &b], &keys, &owner, Mode::Staged);
    released::accept(&b, &signed(&release(two, Some(one), 0, NOW), &owner), NOW, 30).unwrap();
    let of_a = Other::of(&a, &b);
    let lines = look(&b, &[&of_a], NOW);
    assert!(lines.iter().any(|line| line.contains("the owner took this version back")), "{lines:?}");
    assert_eq!(live(&b), Some(1));
    // A refused file is not sent again every minute.
    of_a.asked();
    assert!(look(&b, &[&of_a], NOW + 60).is_empty() && files_of(&of_a.asked()) == 0);
    assert!(look(&b, &[&of_a], NOW + REFUSED_SECONDS).iter().any(|line| line.contains("took this version back")));
}

/// `a` says that the site asks for a sign-in, and its settings do not come. `c`, in the hands of a stranger, says nothing of that.
#[test]
fn a_site_whose_settings_did_not_come_is_taken_from_no_server() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b, c], owner) = servers(&dir, ["a", "b", "c"]);
    let keys = keyset();
    for store in [&a, &b, &c] {
        deploy(&dir, store, &keys, 1, b"<h1>one</h1>");
    }
    deploy(&dir, &c, &keys, 2, b"<h1>for some only</h1>");
    on_main(&[&a, &b, &c], &keys, &owner, Mode::Auto);
    let (of_a, of_c) = (Other::of(&a, &b), Other::of(&c, &b));
    let answers = |words: &str| match words {
        "live" => Ok(format!("access {HOST} 00\n").into_bytes()),
        words if words.starts_with("access ") => cut(),
        words => truth(&of_a, words),
    };
    let lines = look(&b, &[&Bent::new(&answers, &no_file), &of_c], NOW);
    assert!(lines.iter().any(|line| line.contains("did not answer")), "{lines:?}");
    assert_eq!((live(&b), files_of(&of_c.asked())), (Some(1), 0), "{lines:?}");
}

#[test]
fn a_server_that_joins_makes_the_site_and_takes_its_version_and_its_mode() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    without_the_site(&b);
    let of_a = Other::of(&a, &b);
    let look = || look(&b, &[&of_a], NOW);
    assert!(look().is_empty() && b.site_names().is_empty(), "a site that the owner gave to one server stays there");
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let lines = look();
    assert!(lines.iter().any(|line| line.contains("a new site here")) && lines.iter().any(|line| line.contains("version 1 taken from a (accepted: version 1 is live")), "{lines:?}");
    assert_eq!((live(&b), plan_of(&b).mode), (Some(1), Mode::Staged));
    assert_eq!(crate::status::load_publisher(&b.site(HOST).unwrap()).unwrap(), Some(keys.owner.publisher()));
    of_a.asked();
    assert!(look().is_empty(), "nothing is said twice");
    assert_eq!(of_a.asked(), ["live", "sites", "pauses", "releases"]);
    // and the next version waits for the owner there, as on the others
    two_is_live_on_a(&dir, &a, &keys);
    look();
    assert_eq!(live(&b), Some(1));
}

/// `a` is in the hands of a stranger and shows an old version; `c` shows the newer one.
#[test]
fn a_new_server_takes_the_highest_version_and_the_next_one_when_that_does_not_come() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b, c], owner) = servers(&dir, ["a", "b", "c"]);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &c, &keys, 3, b"<h1>three</h1>");
    for store in [&a, &c] {
        netsite::apply(store, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    }
    let (of_a, of_c) = (Other::of(&a, &b), Other::of(&c, &b));
    of_c.left.store(0, Ordering::SeqCst);
    let lines = look(&b, &[&of_a, &of_c], NOW);
    assert!(lines.iter().any(|line| line.contains("version 3 of c did not come")), "{lines:?}");
    assert_eq!(live(&b), Some(1), "a page is better than none");
    without_the_site(&b);
    of_c.left.store(usize::MAX, Ordering::SeqCst);
    netsite::apply(&a, &on_network(&keys, &owner, |site| site.issued = NOW + 5), NOW).unwrap();
    let lines = look(&b, &[&of_a, &of_c], NOW + 5);
    assert_eq!(live(&b), Some(3), "{lines:?}");
}

#[test]
fn a_site_for_some_visitors_shows_nothing_on_a_new_server_before_its_settings_are_there() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    without_the_site(&b);
    let of_a = Other::of(&a, &b);
    // The text is from before the settings, and `a` says that it has some.
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let file = crate::visitor::access::file(&a.site(HOST).unwrap());
    azdrive_cli::tools::perm::make_private_dir(file.parent().unwrap()).unwrap();
    azdrive_cli::tools::perm::write_file(&file, b"settings that do not name b\n", 0o600, true).unwrap();
    assert_eq!(live_text(&a, &b), format!("closed {HOST}\n"), "that it is closed, and no version of it");
    assert_eq!(truth(&of_a, &format!("file {HOST} 1")), Err(NotGiven::NotThere));
    of_a.asked();
    let lines = look(&b, &[&of_a], NOW);
    assert_eq!(lines.iter().filter(|line| line.contains("only some visitors may see it")).count(), 1, "{lines:?}");
    assert!(b.site_names() == [HOST] && live(&b).is_none());
    assert!(look(&b, &[&of_a], NOW).is_empty(), "said once, not at every look");
    assert_eq!(files_of(&of_a.asked()), 0);
    // The text says so too, for servers that say nothing.
    fs::remove_file(&file).unwrap();
    netsite::apply(&a, &on_network(&keys, &owner, |site| (site.closed, site.issued) = (true, NOW + 1)), NOW).unwrap();
    let _ = look(&b, &[&of_a], NOW);
    assert!(live(&b).is_none());
}

#[test]
fn a_site_that_the_owner_took_from_the_network_goes_from_a_server_that_was_off_and_does_not_come_back() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    for store in [&a, &b] {
        netsite::apply(store, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    }
    // b is off, and the owner removes the site everywhere
    crate::control::remove_site(&a, HOST, NOW, NOW + 10).unwrap();
    netsite::apply(&a, &on_network(&keys, &owner, |site| (site.gone, site.issued) = (true, NOW + 11)), NOW).unwrap();
    // a new server asks b first, which still has it
    let lines = look(&a, &[&Other::of(&b, &a)], NOW + 12);
    assert!(lines.is_empty() && a.site_names().is_empty(), "b does not bring it back: {lines:?}");
    let of_a = Other::of(&a, &b);
    let lines = look(&b, &[&of_a], NOW + 12);
    assert!(lines.iter().any(|line| line.contains("took it away from the network main")) && b.site_names().is_empty(), "{lines:?}");
    assert!(b.sites_dir().join(".removed").is_dir(), "the folder is kept");
    // The owner puts another site of that name on b: the word from before is over.
    deploy(&dir, &b, &keys, 4, b"<h1>new</h1>");
    let lines = look(&b, &[&of_a], NOW + 13);
    assert!(lines.is_empty() && b.site_names() == [HOST], "{lines:?}");
}

/// A file that is refused is not sent again every minute.
#[test]
fn a_version_that_was_refused_is_asked_for_again_hours_later() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    on_main(&[&a, &b], &keys, &owner, Mode::Staged);
    fs::remove_file(a.site(HOST).unwrap().publisher_file()).unwrap();
    set_plan(&a, |plan| plan.mode = Mode::Auto);
    deploy(&dir, &a, &keyset(), 5, b"<h1>of somebody else</h1>");
    let of_a = Other::of(&a, &b);
    let files = |now: u64| {
        of_a.asked();
        let _ = look(&b, &[&of_a], now);
        files_of(&of_a.asked())
    };
    assert_eq!((files(NOW), files(NOW + 60), files(NOW + REFUSED_SECONDS)), (1, 0, 1));
}

/// `a` is in the hands of a stranger: it says that it has version 2, and gives a file of its own for it. `c` has the true one, and `b` shows it after the same look.
#[test]
fn a_file_that_was_refused_does_not_keep_the_true_one_of_another_server_away() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b, c], owner) = servers(&dir, ["a", "b", "c"]);
    let keys = keyset();
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &a, &keyset(), 2, b"<h1>of a stranger</h1>");
    deploy(&dir, &c, &keys, 2, b"<h1>two</h1>");
    on_main(&[&a, &b, &c], &keys, &owner, Mode::Auto);
    let (of_a, of_c) = (Other::of(&a, &b), Other::of(&c, &b));
    let lines = look(&b, &[&of_a, &of_c], NOW);
    assert!(lines.len() == 2 && lines[0].contains("version 2 of a refused") && lines[1].contains("version 2 taken from c"), "{lines:?}");
    assert_eq!(live(&b), Some(2));
}

/// Both servers give the same file, which is no version of the site. It is fetched once, and in the next looks neither of them is asked for it.
#[test]
fn a_file_that_was_refused_is_not_fetched_from_the_next_server_either() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b, c], owner) = servers(&dir, ["a", "b", "c"]);
    let (mine, stranger) = (keyset(), keyset());
    deploy(&dir, &b, &mine, 1, b"<h1>mine</h1>");
    deploy(&dir, &a, &stranger, 5, b"<h1>stranger</h1>");
    // The very same file: a second signature would make another one.
    crate::push::accept(&c.ensure_site(HOST).unwrap(), &Limits::default(), NOW, &dir.path().join("push-5.sdt"), crate::push::Put::AsSet).unwrap();
    on_main(&[&a, &b, &c], &mine, &owner, Mode::Auto);
    let (of_a, of_c) = (Other::of(&a, &b), Other::of(&c, &b));
    let lines = look(&b, &[&of_a, &of_c], NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 5 of a refused"), "{lines:?}");
    assert_eq!((of_a.most.lock().unwrap().len(), of_c.most.lock().unwrap().len()), (1, 0));
    assert!(look(&b, &[&of_a, &of_c], NOW + 60).is_empty());
    assert_eq!((of_a.most.lock().unwrap().len(), of_c.most.lock().unwrap().len()), (1, 0));
}

/// `a` is in the hands of a stranger: it names a version 5 that nobody made, and gives the true file of version 2 for it. `c` says the truth. RED when `b` has a note
/// about that file afterwards that keeps version 2 away.
#[test]
fn a_true_file_that_came_under_a_wrong_number_is_taken_under_its_own() {
    let dir = TempDir::new("azproxy-takes");
    let ([_, b, c], owner) = servers(&dir, ["a", "b", "c"]);
    let keys = keyset();
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &c, &keys, 2, b"<h1>two</h1>");
    on_main(&[&b, &c], &keys, &owner, Mode::Auto);
    let of_c = Other::of(&c, &b);
    let answers = |words: &str| match words {
        "live" => Ok(format!("{HOST} 5\n").into_bytes()),
        words if words == format!("file {HOST} 5") => truth(&of_c, &format!("file {HOST} 2")),
        _ => cut(),
    };
    let files = |id: &Digest, to: &Path, most: u64| true_file(&of_c, id, to, most);
    let bent = Bent::new(&answers, &files);
    let lines = look(&b, &[&bent, &of_c], NOW);
    assert!(lines.iter().any(|line| line.contains("version 5 of a refused: it is version 2")) && lines.iter().any(|line| line.contains("version 2 taken from c")), "{lines:?}");
    assert_eq!(live(&b), Some(2));
}

/// `b` went into another network, and its program of before still runs for a second. RED when that program goes on asking for the sites of the network that it left.
#[test]
fn a_program_whose_network_is_over_takes_nothing() {
    let dir = TempDir::new("azproxy-takes");
    let base = rooms::Base::new(dir.path().join("b"));
    drop(base.begin(&mut OsRng).unwrap());
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let a = Store::new(dir.path().join("a"));
    let list = in_network("main", 1, &owner, &[("a", &a), ("b", &server_at(base.root()))]);
    let b = server_at(base.root());
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    on_main(&[&a, &b], &keys, &owner, Mode::Auto);
    let (of_a, own) = (Other::of(&a, &b), crate::control::proxy_fingerprint(&b).unwrap());
    let limits = Limits::default();
    let look = || Takes { store: &b, limits: &limits, list: &list, own: &own, partners: &[&of_a], each: LOOK_TIME }.look(NOW, &mut |_| ());
    deploy(&dir, &a, &keys, 2, b"<h1>two</h1>");
    let lines = look();
    assert!(lines.iter().any(|line| line.contains("version 2 taken from a")), "{lines:?}");
    deploy(&dir, &a, &keys, 3, b"<h1>three</h1>");
    drop(base.enter(rooms::Whose::Network([0x77; 16]), rooms::PATIENCE, &|_| Ok(())).unwrap());
    of_a.asked();
    assert_eq!(look(), Vec::<String>::new());
    assert_eq!((files_of(&of_a.asked()), live(&b)), (0, Some(2)));
}

/// The disk of `b` is nearly full. Its sites need the rest: no byte of the file comes, and `b` says why.
#[test]
fn a_file_for_which_there_is_no_room_is_not_fetched() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, b"<h1>two</h1>");
    let of_a = Other::of(&a, &b);
    let lines = look_with(&b, &crate::deploykey::room::tests::full(), &[&of_a], NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 2 of a did not come") && lines[0].contains("too full"), "{lines:?}");
    assert!(of_a.most.lock().unwrap().is_empty() && incoming(&b).is_empty() && live(&b) == Some(1));
    // There is room again.
    assert_eq!(look(&b, &[&of_a], NOW + 60).len(), 1);
    assert_eq!(live(&b), Some(2));
}

/// Reads the certificate of the site from the disk, as the loop of the proxy does.
fn certificates(store: &Store) -> crate::certs::CertStatus {
    crate::certs::Keeper::new(Arc::new(crate::tls::Certificates::new()), crate::tls::Policy::Hybrid, HOST.to_string()).look(&store.site(HOST).unwrap(), &Limits::default(), NOW).0
}

fn put_certificate(store: &Store, chain: &[u8], key: &[u8]) {
    let site = store.site(HOST).unwrap();
    azdrive_cli::tools::perm::make_private_dir(&site.tls_dir()).unwrap();
    azdrive_cli::tools::perm::write_file(&site.bundle_file(), &crate::certs::join_bundle(chain, key), 0o600, true).unwrap();
}

/// The server `a`, which a stranger has taken over, names a certificate that ends in years, so it is asked first, and it lets the question wait for longer than a
/// server may take in one look. The renewal that `c` has comes in the same look.
#[test]
fn a_slow_server_uses_up_its_own_time_and_not_that_of_the_next_one() {
    let dir = TempDir::new("azproxy-takes");
    let ([b, c], keys, owner) = staged(&dir, ["b", "c"]);
    on_main(&[&b, &c], &keys, &owner, Mode::Staged);
    let pki = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 10 * 86_400), 1, 2);
    put_certificate(&c, &pki.chain_pem, &pki.key_pem);
    let shown = certificates(&c).sha256;
    assert_eq!(certificates(&b).state, crate::certs::State::SelfSigned);
    let each = Duration::from_millis(50);
    let answers = |words: &str| match words {
        "live" => Ok(format!("cert {HOST} 00 {}\n", NOW + 900 * 86_400).into_bytes()),
        words if words.starts_with("certificate ") => {
            std::thread::sleep(each * 2);
            cut()
        }
        _ => Ok(Vec::new()),
    };
    let (slow, of_c) = (Bent::new(&answers, &no_file), Other::of(&c, &b));
    let own = crate::control::proxy_fingerprint(&b).unwrap();
    let list = serverlist::mine(&b).unwrap().unwrap();
    let lines = Takes { store: &b, limits: &Limits::default(), list: &list, own: &own, partners: &[&slow, &of_c], each }.look(NOW, &mut |_| ());
    assert!(slow.asked().contains(&format!("certificate {HOST}")), "it was asked, and before c");
    assert!(lines.iter().any(|line| line.contains("certificate") && line.ends_with("from c")), "{lines:?}");
    assert_eq!(certificates(&b).sha256, shown);
}

/// The certificate goes from `a` to a server that has none, and the renewed one after it.
#[test]
fn a_certificate_and_its_renewal_reach_the_other_servers() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, owner) = staged(&dir, ["a", "b"]);
    let one = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 10 * 86_400), 1, 2);
    let two = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 25 * 86_400), 1, 3);
    let blocks = |pem: &[u8]| -> Vec<String> { String::from_utf8(pem.to_vec()).unwrap().split_inclusive("-----END CERTIFICATE-----\n").map(str::to_string).collect() };
    // the renewal comes with the same certificate of the authority
    let renewed = [blocks(&two.chain_pem)[0].clone(), blocks(&one.chain_pem)[1].clone()].concat();
    put_certificate(&a, &one.chain_pem, &one.key_pem);
    let shown = certificates(&a).sha256;
    assert_eq!(certificates(&b).state, crate::certs::State::SelfSigned);
    let of_a = Other::of(&a, &b);
    let look = || look(&b, &[&of_a], NOW);
    assert!(look().is_empty(), "the owner did not put the site on the network: its key stays");
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let lines = look();
    assert!(lines.iter().any(|line| line.contains("certificate") && line.contains("10 days left") && line.ends_with("from a")), "{lines:?}");
    assert_eq!(certificates(&b).sha256, shown);
    assert!(look().is_empty());
    put_certificate(&a, renewed.as_bytes(), &two.key_pem);
    certificates(&a);
    assert!(look().iter().any(|line| line.contains("25 days left")));
    assert_eq!(certificates(&b).sha256, certificates(&a).sha256);
    // One of another authority that ends later is not as good.
    let stranger = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 900 * 86_400), 7, 8);
    put_certificate(&a, &stranger.chain_pem, &stranger.key_pem);
    certificates(&a);
    let lines = look();
    assert!(lines.len() == 1 && lines[0].contains("is refused"), "{lines:?}");
    assert_ne!(certificates(&b).sha256, certificates(&a).sha256);
    assert!(look().is_empty(), "said once");
}

/// Version 1 is live on `a` and `b`, version `version` with the front page `front` on `a` alone, and the owner put the site on the network.
fn newer_on_a(dir: &TempDir, version: u64, front: &[u8]) -> ([Store; 2], Keyset, SigningKeys) {
    let (stores, owner) = servers(dir, ["a", "b"]);
    let keys = keyset();
    for store in &stores {
        deploy(dir, store, &keys, 1, b"<h1>one</h1>");
    }
    deploy(dir, &stores[0], &keys, version, front);
    on_main(&[&stores[0], &stores[1]], &keys, &owner, Mode::Auto);
    (stores, keys, owner)
}

/// The link breaks in the middle of a file. What came stays for the next look, and one such file at most: a server that names another one at every look and
/// never ends it does not fill the disk.
#[test]
fn a_file_goes_on_from_where_its_link_broke_and_one_unfinished_file_stays_at_most() {
    let large = |first: u8| -> Vec<u8> { std::iter::once(first).chain((0..2_600_000u32).map(|at| (at ^ (at >> 9)).to_be_bytes()[3])).collect() };
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], keys, _) = newer_on_a(&dir, 2, &large(2));
    let of_a = Other::of(&a, &b);
    of_a.left.store(1, Ordering::SeqCst);
    let lines = look(&b, &[&of_a], NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 2 of a did not come"), "{lines:?}");
    let of_two = incoming(&b);
    assert!(of_two.len() == 1 && of_two[0].starts_with(SHARED) && of_two[0].ends_with(".part"), "{of_two:?}");
    // Another file, and its link breaks too.
    deploy(&dir, &a, &keys, 3, &large(3));
    of_a.left.store(2, Ordering::SeqCst);
    let lines = look(&b, &[&of_a], NOW + 60);
    assert!(lines.len() == 1 && lines[0].contains("version 3 of a did not come"), "{lines:?}");
    let of_three = incoming(&b);
    assert!(of_three.len() == 1 && of_three != of_two, "{of_three:?}");
    // The same one again: of its three pieces two are here.
    of_a.left.store(usize::MAX, Ordering::SeqCst);
    of_a.gave.store(0, Ordering::SeqCst);
    let lines = look(&b, &[&of_a], NOW + 120);
    assert!(lines.len() == 1 && lines[0].contains("version 3 taken from a"), "{lines:?}");
    assert_eq!((live(&b), of_a.gave.load(Ordering::SeqCst)), (Some(3), 1));
    assert!(incoming(&b).is_empty());
}

/// The cap of a file is asked twice: of the size that the other server names, and of the sheet of the file, before its first byte is written.
#[test]
fn a_file_over_the_cap_is_not_fetched_whatever_size_the_other_server_names() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, &[b'x'; 20_000]);
    let of_a = Other::of(&a, &b);
    let limits = Limits { sdt: azlin_sdt::Limits { container_bytes: 10_000, ..azlin_sdt::Limits::default() }, ..Limits::default() };
    let lines = look_with(&b, &limits, &[&of_a], NOW);
    assert!(lines.len() == 1 && lines[0].contains("this server takes at most 10000"), "{lines:?}");
    assert!(of_a.most.lock().unwrap().is_empty(), "not begun");
    let answers = |words: &str| {
        let answer = truth(&of_a, words)?;
        if !words.starts_with("file ") {
            return Ok(answer);
        }
        let answer = String::from_utf8(answer).unwrap();
        Ok(format!("{} 5", answer.split_once(' ').unwrap().0).into_bytes())
    };
    let lines = look_with(&b, &limits, &[&Bent::new(&answers, &|id, to, most| true_file(&of_a, id, to, most))], NOW + 60);
    assert!(lines.len() == 1 && lines[0].contains("this server takes 5 at most"), "{lines:?}");
    assert_eq!((of_a.most.lock().unwrap().clone(), of_a.gave.load(Ordering::SeqCst)), (vec![5], 0));
    assert!(incoming(&b).is_empty() && live(&b) == Some(1));
}

/// Instead of the digest and the size of the file, a server that a stranger took over says something else.
#[test]
fn words_that_name_no_file_bring_none() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, b"<h1>two</h1>");
    let of_a = Other::of(&a, &b);
    let digest = hex(&[0xab; 48]);
    let long = format!("{digest}ab 5");
    for (words, why) in [
        (b"".as_slice(), "does not say which file"),
        (b"ok".as_slice(), "does not say which file"),
        (digest.as_bytes(), "does not say which file"),
        (long.as_bytes(), "does not say which file"),
        (b"../../../../etc/passwd 5".as_slice(), "does not say which file"),
        (b"\xff\xfe 5".as_slice(), "it is not text"),
        // It names a file that it does not give.
        (format!("{digest} 5").as_bytes(), "it has not got the file"),
    ] {
        let answers = |question: &str| if question.starts_with("file ") { Ok(words.to_vec()) } else { truth(&of_a, question) };
        let lines = look(&b, &[&Bent::new(&answers, &|id, to, most| true_file(&of_a, id, to, most))], NOW);
        assert!(lines.len() == 1 && lines[0].contains("version 2 of a did not come") && lines[0].contains(why), "{}: {lines:?}", String::from_utf8_lossy(words));
        assert!(incoming(&b).is_empty() && live(&b) == Some(1));
    }
}

/// A server that a stranger took over says that version 9 is there, and gives another file for it: an older version of the site, the one that is live here already,
/// or bytes that nobody signed. Nothing of the site changes, and the file is not sent again a minute later.
#[test]
fn a_file_that_is_not_the_version_that_was_named_changes_nothing_and_does_not_come_every_minute() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, b"<h1>two</h1>");
    let of_a = Other::of(&a, &b);
    assert_eq!(look(&b, &[&of_a], NOW).len(), 1);
    assert_eq!(live(&b), Some(2));
    let refused = refused_file(&b.site(HOST).unwrap());
    let file_of = |version: u64| fs::read(dir.path().join(format!("push-{version}.sdt"))).unwrap();
    for (what, bytes) in [("an older version", file_of(1)), ("the live one", file_of(2)), ("no signed file", b"nothing that anybody signed".to_vec())] {
        let answers = |words: &str| match words {
            "live" => Ok(format!("{HOST} 9\n").into_bytes()),
            words if words.starts_with("file ") => Ok(format!("{} {}", hex(&[0xcd; 48]), bytes.len()).into_bytes()),
            words => truth(&of_a, words),
        };
        let files = |_: &Digest, to: &Path, _: u64| {
            fs::write(to, &bytes).unwrap();
            Ok(())
        };
        let bent = Bent::new(&answers, &files);
        let lines = look(&b, &[&bent], NOW);
        assert!(lines.len() == 1 && live(&b) == Some(2), "{what}: {lines:?}");
        assert!(incoming(&b).is_empty(), "{what}");
        assert_eq!(files_of(&bent.asked()), 1, "{what}");
        let lines = look(&b, &[&bent], NOW + 60);
        assert_eq!((files_of(&bent.asked()), lines), (0, Vec::new()), "{what}: a minute later");
        fs::remove_file(&refused).unwrap();
    }
}

/// `a` was started a moment ago, and nobody has told it yet that its list is the newest one: whoever asks it may have been taken out.
#[test]
fn a_server_that_has_just_started_is_asked_again_later() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, b"<h1>two</h1>");
    let of_a = Other::just_started(&a, &b);
    assert!(look(&b, &[&of_a], NOW).is_empty());
    assert_eq!(of_a.asked(), ["live"]);
    // It speaks to another server, and b takes the version with its next look.
    let of_a = Other::of(&a, &b);
    let _ = look(&b, &[&of_a], NOW + 60);
    assert_eq!(live(&b), Some(2));
}

/// One server that says nothing holds a look up for a short time only, for all but a file.
#[test]
fn a_short_answer_has_ten_seconds() {
    let dir = TempDir::new("azproxy-takes");
    let ([a, b], ..) = newer_on_a(&dir, 2, b"<h1>two</h1>");
    let of_a = Other::of(&a, &b);
    let _ = look(&b, &[&of_a], NOW);
    let asked = of_a.log.lock().unwrap().clone();
    assert!(asked.iter().any(|asked| asked.words.starts_with("file ")), "{asked:?}");
    for asked in asked {
        let most = if asked.words.starts_with("file ") { FILE_TIME } else { PEER_TIME };
        assert_eq!(asked.wait, most, "{}", asked.words);
    }
}
