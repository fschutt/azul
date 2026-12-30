//! How a server gets into its network and out of it: what it does until another one has confirmed its list, that all links and threads end with the network, and
//! that a server which was taken out gets nothing more. The servers are those of `hub_test.rs`.

use std::{
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azlin_mesh::{
    link,
    list::{List, Signed},
    peer::Failed,
};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

#[cfg(target_os = "linux")]
use super::hub_tests::{comes_back, goes_out, list_of};
use super::{
    hub::Hub,
    hub_tests::{
        clock, dir_of, get, has_a_file, list, look_around, node, on_network, owner, servers_of,
        soon, start, Node, EVERYWHERE, NOW,
    },
    joined::Joined,
    peer::Peer,
    secrets::Secret,
};
use crate::{
    config::NetworkPages,
    fixtures::HOST,
    pause::{self, Pause},
    released::{self, Database, Release},
    serverlist,
    store::{version_name, SIGNED_FILE},
    visitor::access::{self, Access, Settings},
};

/// The time that a question may take whose end is not what a test is about.
const ANSWER: Duration = Duration::from_secs(10);
/// By when something has happened that needs no time by itself, on a machine that builds beside the tests. It is shorter than each time after which
/// the thing would happen without what is tested.
const SOON: Duration = Duration::from_secs(20);

/// The first record of the answer of `peer`.
fn word(peer: &Peer, question: &str) -> Result<String, Failed> {
    peer.ask(question, 4 * 1024 * 1024, ANSWER)
        .map(|(word, _)| word)
}

/// The server `to`, as `from` has it.
fn peer_of(from: &Node, to: &Node) -> Arc<Peer> {
    from.hub()
        .peers()
        .into_iter()
        .find(|peer| peer.id == to.hub().own())
        .unwrap()
}

/// The threads of a hub as `azproxy serve` has them, and the lines that it wrote into the log.
struct Runs {
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
    log: Arc<Mutex<Vec<String>>>,
}

fn runs(hub: &Arc<Hub>) -> Runs {
    let (stop, log) = (
        Arc::new(AtomicBool::new(false)),
        Arc::<Mutex<Vec<String>>>::default(),
    );
    let (hub, flag, lines) = (Arc::clone(hub), Arc::clone(&stop), Arc::clone(&log));
    let thread = thread::spawn(move || {
        hub.run(&flag, &mut |line| {
            lines.lock().unwrap().push(line.to_string())
        })
    });
    Runs { stop, thread, log }
}

impl Runs {
    fn end(self) {
        self.stop.store(true, Ordering::SeqCst);
        soon(SOON, "the threads of the hub have ended", || {
            self.thread.is_finished()
        });
        self.thread.join().unwrap();
    }
}

/// A server that takes links as every other one does, and never answers a question. It ends when it is dropped.
struct Silent {
    /// The questions that it got.
    asked: mpsc::Receiver<String>,
    is_over: Arc<AtomicBool>,
    address: std::net::SocketAddr,
    accepts: Option<thread::JoinHandle<()>>,
}

impl Silent {
    /// In place of the listener of `node`, which has the list already; `listener` is the one whose address the list has.
    fn new(node: &Node, listener: TcpListener) -> Silent {
        let joined = Arc::new(Joined::of(&node.store, "main", &clock()).unwrap());
        joined.begin();
        let (says, asked) = mpsc::channel();
        let (is_over, address) = (
            Arc::new(AtomicBool::new(false)),
            listener.local_addr().unwrap(),
        );
        let ended = Arc::clone(&is_over);
        let accepts = thread::spawn(move || {
            let mut links = Vec::new();
            for stream in listener.incoming() {
                if ended.load(Ordering::SeqCst) {
                    break;
                }
                let (stream, joined, says) = (stream.unwrap(), Arc::clone(&joined), says.clone());
                links.push(thread::spawn(move || {
                    let place = joined
                        .door()
                        .unwrap()
                        .enter(stream.peer_addr().unwrap())
                        .unwrap();
                    let Ok(mut link) = link::answer(joined.net.me(), place, stream, Vec::new())
                    else {
                        return;
                    };
                    // It ends when the other side closes the link.
                    while let Ok(question) =
                        link.question(Instant::now() + Duration::from_secs(600))
                    {
                        // drop: the test does not listen any more
                        drop(says.send(String::from_utf8_lossy(&question).to_string()));
                    }
                }));
            }
            drop(links);
        });
        Silent {
            asked,
            is_over,
            address,
            accepts: Some(accepts),
        }
    }

    /// Waits until it is asked `question`.
    fn hears(&self, question: &str) {
        let end = Instant::now() + SOON;
        while self
            .asked
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|_| panic!("nobody asked {question}"))
            != question
        {}
    }
}

impl Drop for Silent {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::SeqCst);
        // It waits for the next connection until there is one.
        drop(TcpStream::connect(self.address));
        self.accepts
            .take()
            .into_iter()
            .for_each(|accepts| drop(accepts.join()));
    }
}

// ---- the start ----

#[test]
fn a_network_with_one_server_waits_for_nobody() {
    let dir = TempDir::new("joined");
    let mut a = node(&dir, "a", true, "");
    list(&[&a], &[&a]);
    a.wakes(NetworkPages::Own);
    assert!(a.hub().joined().unwrap().door().is_none());
    a.look();
    let joined = a.hub().joined().unwrap();
    assert!(
        joined.door().is_some() && joined.is_confirmed(),
        "there is nobody who could have a newer list"
    );
    assert!(get(&a, "/x").ends_with("a 0"));
}

/// The power comes back, and each server asks the others while none of them lets anybody in.
#[test]
fn servers_that_all_start_at_the_same_moment_do_not_wait_for_each_other() {
    let dir = TempDir::new("joined");
    let mut nodes = ["a", "b", "c"].map(|name| node(&dir, name, true, ""));
    {
        let all: Vec<&Node> = nodes.iter().collect();
        list(&all, &all);
    }
    nodes
        .iter_mut()
        .for_each(|node| node.wakes(NetworkPages::Own));
    let begin: Vec<_> = nodes
        .iter()
        .map(|node| Arc::clone(node.hub()))
        .map(|hub| thread::spawn(move || hub.begin()))
        .collect();
    soon(Duration::from_secs(60), "every server has begun", || {
        begin.iter().all(thread::JoinHandle::is_finished)
    });
    begin.into_iter().for_each(|begun| begun.join().unwrap());
    assert!(nodes
        .iter()
        .all(|node| node.hub().joined().unwrap().door().is_some()));
    look_around(&nodes.iter().collect::<Vec<_>>());
    for node in &nodes {
        assert!(node.hub().joined().unwrap().is_confirmed());
        assert!(
            node.hub().peers().len() == 2 && node.hub().peers().iter().all(|peer| peer.is_up()),
            "{}",
            node.hub().status()
        );
    }
}

/// The owner may have taken a server out while this one was off. Until another server has said which list it has, this one shows its pages and hands out nothing.
#[test]
fn a_server_that_starts_while_all_others_are_away_shows_its_pages_and_gives_nothing_until_one_of_them_is_back(
) {
    let dir = TempDir::new("joined");
    let (mut a, mut b, c) = (
        node(&dir, "a", true, EVERYWHERE),
        node(&dir, "b", false, EVERYWHERE),
        node(&dir, "c", false, EVERYWHERE),
    );
    has_a_file(&a);
    Secret {
        name: "APP_SECRET".to_string(),
        value: "of-a".to_string(),
        made: 1_700_000_000,
    }
    .keep(&a.store, HOST)
    .unwrap();
    let all = [&a, &b, &c];
    list(&all, &all);
    c.goes_down();
    // b does not answer yet, and what it asks below says nothing of its list.
    b.wakes(NetworkPages::Own);
    a.wakes(NetworkPages::Own);
    a.look();
    assert!(!a.hub().joined().unwrap().is_confirmed());
    assert!(get(&a, "/static/a.css").contains("body{}") && get(&a, "/x").ends_with("a 0"));
    let to_a = peer_of(&b, &a);
    let held_back = [
        "give live",
        "give sites",
        "give file HOST 1",
        "give certificate HOST",
        "secret HOST APP_SECRET",
        "files-digest HOST",
        "files-index HOST uploads",
        "file HOST uploads a.png",
    ]
    .map(|question| question.replace("HOST", HOST));
    for question in &held_back {
        assert_eq!(word(&to_a, question).unwrap(), "wait", "{question}");
    }
    assert_eq!(
        word(&to_a, "health").unwrap(),
        "ok",
        "how it stands is no secret of the network"
    );
    assert!(
        !a.hub().joined().unwrap().is_confirmed(),
        "no question but the one for the list confirms it"
    );
    // Now b asks for a newer list, and says with that which one it has.
    b.hub().begin();
    assert!(a.hub().joined().unwrap().is_confirmed() && b.hub().joined().unwrap().is_confirmed());
    for question in &held_back {
        assert_ne!(word(&to_a, question).unwrap(), "wait", "{question}");
    }
    assert_eq!(
        (
            word(&to_a, &held_back[0]).unwrap(),
            word(&to_a, &held_back[4]).unwrap()
        ),
        ("ok".to_string(), "ok".to_string())
    );
}

// ---- the end ----

#[test]
fn the_end_of_a_server_does_not_wait_for_another_one_that_says_nothing() {
    let dir = TempDir::new("joined");
    let (mut a, mut b, mut c) = (
        node(&dir, "a", false, ""),
        node(&dir, "b", false, ""),
        node(&dir, "c", false, ""),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    b.peer_addr = listener.local_addr().unwrap();
    let all = [&a, &b, &c];
    list(&all, &all);
    [&mut a, &mut c]
        .into_iter()
        .for_each(|node| node.wakes(NetworkPages::Own));
    let silent = Silent::new(&b, listener);
    // A question that may take ten minutes.
    let to_b = a
        .hub()
        .peers()
        .into_iter()
        .find(|peer| peer.name == "b")
        .unwrap();
    let waits = thread::spawn(move || to_b.ask("health", 1024, Duration::from_secs(600)).is_err());
    silent.hears("health");
    a.hub().end();
    soon(SOON, "the question has ended with the server", || {
        waits.is_finished()
    });
    assert!(waits.join().unwrap());
    assert!(a.hub().joined().is_none());
    drop(a.hub().look_at_lists());
    assert!(
        a.hub().joined().is_none(),
        "a server that has ended gets into no network any more"
    );
    // The same with the threads that watch the others. The first question for the list has no answer either: it ends by itself, and the door is opened.
    c.hub().begin();
    assert!(c.hub().joined().unwrap().door().is_some());
    let threads = runs(c.hub());
    silent.hears("health");
    threads.end();
}

/// Runs the test `name` of this file by itself, in another process of this program: it counts the files and threads of the whole process, and the tests beside it have
/// some of their own.
#[cfg(target_os = "linux")]
fn alone(name: &str) {
    let dir = TempDir::new("alone");
    let said = dir.path().join("said.txt");
    // Both write at the end of the file, else the one writes over what the other said.
    let end_of_it = || std::fs::OpenOptions::new().create(true).append(true).open(&said).unwrap();
    let (out, errors) = (end_of_it(), end_of_it());
    let path = format!("{}::{name}", module_path!().split_once("::").unwrap().1);
    let mut program = std::process::Command::new(std::env::current_exe().unwrap());
    let mut child = program
        .args([
            "--exact",
            &path,
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(errors)
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(600);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= end {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let said = String::from_utf8_lossy(&std::fs::read(&said).unwrap()).to_string();
    assert!(
        status.is_some_and(|status| status.success()) && said.contains("1 passed"),
        "{status:?}\n{said}"
    );
}

/// How often servers come and go, and how many files or threads may be there afterwards that were not there before: fewer than one for each turn.
#[cfg(target_os = "linux")]
const TURNS: usize = 12;
#[cfg(target_os = "linux")]
const MORE: usize = 8;

/// The files that this process has open, and its threads.
#[cfg(target_os = "linux")]
fn open_now() -> (usize, usize) {
    let count = |folder: &str| std::fs::read_dir(folder).unwrap().count();
    (count("/proc/self/fd"), count("/proc/self/task"))
}

/// A thread of a listener waits a few seconds for the next connection before it ends.
#[cfg(target_os = "linux")]
fn nothing_is_left_over(before: (usize, usize)) {
    soon(
        Duration::from_secs(60),
        "the files and threads are gone",
        || {
            let now = open_now();
            now.0 <= before.0 + MORE && now.1 <= before.1 + MORE
        },
    );
}

#[cfg(target_os = "linux")]
#[test]
fn servers_that_ended_leave_no_file_and_no_thread_behind() {
    alone("counts_what_servers_that_ended_leave_behind");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by the test above, in a process of its own"]
fn counts_what_servers_that_ended_leave_behind() {
    let before = open_now();
    for _ in 0..TURNS {
        let dir = TempDir::new("joined");
        let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
        start(&mut [&mut a, &mut b]);
        let threads = [&a, &b].map(|node| runs(node.hub()));
        assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
        threads.into_iter().for_each(Runs::end);
    }
    nothing_is_left_over(before);
}

#[cfg(target_os = "linux")]
#[test]
fn a_member_that_leaves_and_comes_back_leaves_no_file_and_no_thread_behind() {
    alone("counts_what_a_member_that_comes_and_goes_leaves_behind");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by the test above, in a process of its own"]
fn counts_what_a_member_that_comes_and_goes_leaves_behind() {
    let dir = TempDir::new("joined");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let threads = [&a, &b].map(|node| runs(node.hub()));
    let turn = || {
        goes_out(&b, &[&a]);
        comes_back(&b, &[&a, &b]);
        look_around(&[&a, &b]);
        assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    };
    turn();
    let before = open_now();
    (0..TURNS).for_each(|_| turn());
    nothing_is_left_over(before);
    threads.into_iter().for_each(Runs::end);
}

#[cfg(target_os = "linux")]
#[test]
fn a_server_that_changes_its_network_leaves_no_file_and_no_thread_behind() {
    alone("counts_what_a_server_that_changes_its_network_leaves_behind");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "started by the test above, in a process of its own"]
fn counts_what_a_server_that_changes_its_network_leaves_behind() {
    let dir = TempDir::new("joined");
    let (mut a, mut b, mut c) = (
        node(&dir, "a", false, ""),
        node(&dir, "b", true, ""),
        node(&dir, "c", false, ""),
    );
    list(&[&a], &[&a]);
    list_of("other", &[&b, &c], &[&b, &c]);
    [&mut a, &mut b, &mut c]
        .into_iter()
        .for_each(|node| node.wakes(NetworkPages::Own));
    let threads = [&a, &b, &c].map(|node| runs(node.hub()));
    // Out of the one network, with a new key for the links into the other one.
    let turn = |from: (&str, &Node), to: (&str, &Node)| {
        list_of(from.0, &[&b, from.1], &[from.1]);
        b.store.new_link_key().unwrap();
        list_of(to.0, &[&b, to.1], &[&b, to.1]);
        look_around(&[&a, &b, &c]);
        assert_eq!(b.hub().joined().unwrap().net.network(), to.0);
        soon(SOON, "the other server hands its visitor to b", || {
            look_around(&[&a, &b, &c]);
            get(to.1, "/x").starts_with("HTTP/1.1 200")
        });
    };
    let change = || {
        turn(("other", &c), ("main", &a));
        turn(("main", &a), ("other", &c));
    };
    change();
    let before = open_now();
    (0..TURNS / 2).for_each(|_| change());
    nothing_is_left_over(before);
    threads.into_iter().for_each(Runs::end);
}

// ---- who gets something ----

/// a was off while the owner took it out: it holds the list that names it, and links that are open. The third server has the same address as a here, so the
/// address alone refuses nothing.
#[test]
fn a_server_that_was_taken_out_loses_its_links_at_the_next_look_and_gets_nothing_more() {
    let dir = TempDir::new("joined");
    let (mut a, mut b, c) = (
        node(&dir, "a", false, ""),
        node(&dir, "b", true, ""),
        node(&dir, "c", false, ""),
    );
    let all = [&a, &b, &c];
    list(&all, &all);
    c.goes_down();
    [&mut a, &mut b]
        .into_iter()
        .for_each(|node| node.wakes(NetworkPages::Own));
    look_around(&[&a, &b]);
    let (to_b, joined) = (peer_of(&a, &b), b.hub().joined().unwrap());
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200") && joined.coming() > 0);
    list(&[&b], &[&b, &c]);
    drop(b.hub().look_at_lists());
    // a says nothing meanwhile: its links are closed all the same.
    soon(SOON, "the links of a are closed", || joined.coming() == 0);
    assert!(b.hub().peers().iter().all(|peer| peer.id != a.hub().own()));
    let id = "00".repeat(48);
    for question in [
        "health",
        "give live",
        "give file HOST 1",
        "secret HOST APP_SECRET",
        "file HOST uploads a.png",
        "page HOST x",
        "pass HOST",
        &format!("mesh-file sheet {id}"),
    ]
    .map(|question| question.replace("HOST", HOST))
    {
        assert!(word(&to_b, &question).is_err(), "{question}");
    }
    assert!(
        a.hub().joined().unwrap().net.compare(to_b.links()).is_err(),
        "nor does it get the list that takes it out"
    );
    let seen = b.runner.as_ref().unwrap().seen.lock().unwrap().len();
    assert!(get(&a, "/x").starts_with("HTTP/1.1 50"));
    assert_eq!(b.runner.as_ref().unwrap().seen.lock().unwrap().len(), seen);
}

/// A name that no server has.
const NOBODY: &str = "nobody.example.org";

/// What `asker` hears to a question.
fn hears(peer: &Peer, question: &str) -> (String, String) {
    let (word, body) = peer.ask(question, 4 * 1024 * 1024, ANSWER).unwrap();
    // An answer can be a file, which is no text.
    (word, String::from_utf8_lossy(&body).into_owned())
}

/// b was in a network with the site, and the owner moved it to the network of a. It goes on showing the site to its own visitors. a, in the hands of a stranger, asks b for
/// everything that a server of a network can ask for, and hears of the site what it hears of a name that nobody has. The network before had another name, or it had the same one
/// and was deleted and founded again.
#[test]
fn a_server_that_was_moved_gives_nothing_of_the_sites_of_its_network_from_before() {
    for before in ["clinic", "main"] {
        let dir = TempDir::new("joined");
        let (mut a, mut b, c) = (
            node(&dir, "a", false, EVERYWHERE),
            node(&dir, "b", true, EVERYWHERE),
            node(&dir, "c", false, ""),
        );
        // The network from before, with c in it. b has the version, a secret that azproxy made, a pause that is over, a release, and a write that it told of.
        let origin = servers_of("first", before, &[&b], &[&b, &c]);
        on_network(&b, before, origin);
        let (site, name) = (b.store.site(HOST).unwrap(), version_name(1, &[7; 32]));
        let version = site.versions_dir().join(&name);
        std::fs::create_dir_all(&version).unwrap();
        std::fs::copy(dir.path().join("site.sdt"), version.join(SIGNED_FILE)).unwrap();
        site.set_current(&name).unwrap();
        let secret = Secret {
            name: "APP_SECRET".to_string(),
            value: "of-b".to_string(),
            made: 1_700_000_000,
        };
        secret.keep(&b.store, HOST).unwrap();
        let pause = Pause {
            network: before.to_string(),
            origin,
            host: HOST.to_string(),
            paused: false,
            issued: NOW,
        };
        let signed = pause::sign(&pause, owner(), NOW, &mut OsRng).unwrap();
        let _taken = pause::accept(&b.store, &signed, NOW).unwrap();
        let release = Release {
            network: before.to_string(),
            origin,
            host: HOST.to_string(),
            new: [7; 32],
            old: None,
            percent: 100,
            database: Database::NotOnAFile,
            issued: NOW,
        };
        let signed = released::sign(&release, owner(), NOW, &mut OsRng).unwrap();
        let _taken = released::accept(&b.store, &signed, NOW, 30).unwrap();
        b.wakes(NetworkPages::Shared);
        b.hub().begin();
        look_around(&[&b]);
        b.hub().wrote(HOST);
        // The move.
        servers_of("first", before, &[&b], &[&c]);
        b.store.new_link_key().unwrap();
        let now = servers_of("second", "main", &[&a, &b], &[&a, &b]);
        assert_ne!(now, origin);
        // a has a site of that name in this network.
        on_network(&a, "main", now);
        a.wakes(NetworkPages::Shared);
        look_around(&[&a, &b]);
        let to_b = peer_of(&a, &b);
        assert!(to_b.is_up(), "they are in one network");

        let root = azlin_sdt::text::hex(&b.sites.get(HOST).unwrap().get().unwrap().root);
        let request = format!("address 192.0.2.1\nbody 100\nwait 5\noffer\n\nGET /x HTTP/1.1\r\nHost: {HOST}\r\n\r\n");
        let build = "ab".repeat(32);
        // Those that b answers for a site of the network, and those to which this site has no answer anyway.
        let has = [
            "give site HOST".to_string(),
            "give file HOST 1".to_string(),
            "secret HOST APP_SECRET".to_string(),
            "files-digest HOST".to_string(),
            "files-index HOST uploads".to_string(),
            format!("page HOST {root} make plain 80 computer \n/page"),
        ];
        let has_not = [
            "give release HOST".to_string(),
            "give pause HOST".to_string(),
            "give access HOST".to_string(),
            "give deploys HOST".to_string(),
            "give certificate HOST".to_string(),
            format!("give build HOST {build}"),
            "file HOST uploads a.png".to_string(),
            "files HOST\nall".to_string(),
            "numbers get HOST 0".to_string(),
            format!("pass HOST\n{request}"),
        ];
        let of = |question: &str, host: &str| hears(&to_b, &question.replacen("HOST", host, 1));
        for question in has.iter().chain(&has_not) {
            assert_eq!(of(question, HOST), of(question, NOBODY), "{before}: {question}");
        }
        let missed = format!("missed {} 1 1", b.hub().boot());
        let lists = ["give live", "give sites", "give releases", "give pauses", "health", "numbers list", &missed];
        for question in lists {
            let (word, body) = hears(&to_b, question);
            assert!(!body.contains(HOST) && !word.contains(HOST), "{before}: {question}: {word} {body}");
        }
        assert_eq!(hears(&to_b, &missed).0, "ok", "the number is there, and says nothing else");
        // Neither does b count for the site of a, nor a for the one of b, which goes on.
        let seen = || b.runner.as_ref().unwrap().seen.lock().unwrap().len();
        let runs = seen();
        assert!(get(&a, "/x").starts_with("HTTP/1.1 50"));
        assert_eq!(seen(), runs);
        assert!(get(&b, "/x").starts_with("HTTP/1.1 200"));
        assert!(b.hub().partners(HOST).is_empty());
        assert_eq!(site.current().unwrap().map(|version| version.ends_with(&name)), Some(true));

        // The same questions when the owner puts the site on the network of a too: each of them asks for something that is there.
        on_network(&b, "main", now);
        soon(SOON, "b knows of the word of the owner", || !b.hub().partners(HOST).is_empty());
        look_around(&[&a, &b]);
        b.hub().files_seen(HOST);
        for question in &has {
            assert_ne!(of(question, HOST), of(question, NOBODY), "{before}: {question}");
        }
        for question in ["give live", "give sites", "health", &missed] {
            assert!(hears(&to_b, question).1.contains(HOST), "{before}: {question}");
        }
        assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    }
}

/// The settings of the site on a name b. c is in the same network and heard somewhere which file it is.
#[test]
fn a_server_that_may_not_have_a_closed_site_gets_no_file_of_it_for_the_right_digest() {
    let dir = TempDir::new("joined");
    let (mut a, mut b, mut c) = (
        node(&dir, "a", false, ""),
        node(&dir, "b", false, ""),
        node(&dir, "c", false, ""),
    );
    start(&mut [&mut a, &mut b, &mut c]);
    let (site, name) = (a.store.site(HOST).unwrap(), version_name(1, &[7; 32]));
    let version = site.versions_dir().join(&name);
    std::fs::create_dir_all(&version).unwrap();
    std::fs::copy(dir.path().join("site.sdt"), version.join(SIGNED_FILE)).unwrap();
    site.set_current(&name).unwrap();
    let settings = |access: &Access| {
        let text = access::sign(access, owner(), NOW, &mut OsRng).unwrap();
        assert!(
            access::accept(&a.store, &text, access::From::Peer, NOW)
                .unwrap()
                .new
        );
    };
    let ids = |nodes: &[&Node]| {
        nodes
            .iter()
            .map(|node| crate::serverlist::here(&node.store).unwrap())
            .collect::<Vec<_>>()
    };
    let users = serde_json::json!({ "mode": "users", "require": ["/members/*"], "users": { "table": "users", "id": "id", "login": "login", "hash": "hash", "kinds": ["bcrypt"] } });
    let first = Access::first(
        HOST,
        ids(&[&a, &b]),
        Settings::from_json(&users, None).unwrap(),
        NOW,
        &mut OsRng,
    )
    .unwrap();
    settings(&first);

    let (b_to_a, c_to_a) = (peer_of(&b, &a), peer_of(&c, &a));
    let (said, which) = b_to_a
        .ask(&format!("give file {HOST} 1"), 4096, ANSWER)
        .unwrap();
    let which = String::from_utf8(which.to_vec()).unwrap();
    let digest = which.split(' ').next().unwrap();
    assert_eq!((said.as_str(), digest.len()), ("ok", 96));
    let questions = [
        format!("mesh-file sheet {digest}"),
        format!("mesh-file has {digest}"),
        format!("mesh-file piece {digest} 0"),
    ];
    let hears = |peer: &Peer| {
        questions
            .each_ref()
            .map(|question| word(peer, question).unwrap())
    };
    assert_eq!(hears(&b_to_a), ["sheet", "all", "piece"]);
    assert_eq!(hears(&c_to_a), ["none"; 3]);
    assert_eq!(
        word(&c_to_a, &format!("give file {HOST} 1")).unwrap(),
        "none"
    );
    // The owner takes b out of the settings, and the file lies on the shelf still.
    settings(&first.for_servers(ids(&[&a]), NOW));
    assert_eq!(hears(&b_to_a), ["none"; 3]);
}

/// Somebody has the key of b out of a backup, and a machine at the address of c.
#[test]
fn the_right_key_from_the_address_of_another_server_opens_nothing_and_is_said_once() {
    let dir = TempDir::new("joined");
    let (mut a, mut b, mut c) = (
        node(&dir, "a", false, ""),
        node(&dir, "b", false, ""),
        node(&dir, "c", false, ""),
    );
    // By the list b is somewhere else. All that it opens here comes from 127.0.0.1, where a and c are.
    b.peer_addr.set_ip([127, 0, 0, 2].into());
    start(&mut [&mut a, &mut b, &mut c]);
    let threads = runs(a.hub());
    let (b_to_a, c_to_a) = (peer_of(&b, &a), peer_of(&c, &a));
    assert_eq!(word(&c_to_a, "health").unwrap(), "ok");
    for _ in 0..3 {
        assert!(word(&b_to_a, "health").is_err());
        assert!(b
            .hub()
            .joined()
            .unwrap()
            .net
            .compare(b_to_a.links())
            .is_err());
    }
    let said = |log: &Mutex<Vec<String>>| {
        log.lock()
            .unwrap()
            .iter()
            .filter(|line| line.contains(&format!("the key of the server {}", b.hub().own())))
            .count()
    };
    soon(SOON, "the log says it", || said(&threads.log) > 0);
    assert!(word(&b_to_a, "health").is_err());
    let log = Arc::clone(&threads.log);
    threads.end();
    assert_eq!(said(&log), 1, "{log:?}");
}

/// The list does not name b, and its file cannot be taken away, so b asks nobody for a moment. Then a list comes that names it with the same key.
#[test]
fn a_server_that_could_not_use_its_list_for_a_moment_talks_over_the_same_links_again() {
    let dir = TempDir::new("joined");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let joined = b.hub().joined().unwrap();
    let first = joined.net.kept().held().known().unwrap().list().clone();
    // The program of the owner names in each list who was taken out, so a server comes back with another key. This list only leaves b out.
    let signed = |serial: u64, change: &dyn Fn(&mut List)| {
        let mut list = List {
            serial,
            ..first.clone()
        };
        change(&mut list);
        Signed::sign(list, owner(), &mut OsRng)
            .unwrap()
            .text()
            .to_string()
    };
    // What says that a server left lies beside the list. A folder in its place cannot be replaced.
    let left = dir_of(&b).join("main.txt.left");
    perm::make_private_dir(&left).unwrap();
    assert!(serverlist::accept(
        &b.store,
        &signed(2, &|list| list.servers.retain(|server| server.name != "b"))
    )
    .is_err());
    assert!(b.hub().look_at_lists().is_some());
    assert!(b.hub().peers().is_empty() && b.hub().roster().list.is_none());
    std::fs::remove_dir(left).unwrap();
    let text = signed(3, &|_| ());
    for node in [&a, &b] {
        let _taken = serverlist::accept(&node.store, &text).unwrap();
        assert_eq!(node.hub().look_at_lists(), None);
    }
    assert!(
        Arc::ptr_eq(&joined, &b.hub().joined().unwrap()),
        "it was in the network all the time"
    );
    assert_eq!(word(&peer_of(&b, &a), "health").unwrap(), "ok");
    look_around(&[&a, &b]);
    assert!([&a, &b].iter().all(|node| node.hub().peers()[0].is_up()));
}
