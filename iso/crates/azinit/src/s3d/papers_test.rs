//! What becomes of the operator's papers: who takes them, who hands them on, and which ones change nothing.

use std::cell::RefCell;
use std::path::Path;
use std::sync::Mutex;

use azlin_proto::placement::fixture::{
    databases, first, map_key, map_key_of, root, root_of, server, unseal_of, vouched,
};
use azlin_proto::placement::map::{ClusterMap, Rule};
use azlin_proto::placement::sign::MapKey;

use super::super::BuildKind;
use super::*;

const T0: i64 = 1_760_000_000;

/// The map with the servers 1 to 3, as the operator founded the cluster.
fn founding() -> ClusterMap {
    let mut map = first("eu1", Rule::ONE_SERVER, T0);
    map.dcs.push(azlin_proto::placement::fixture::dc(1));
    map.servers.extend((1..=3).map(|id| server(id, 1)));
    map.seeds = vec![1];
    map
}

/// One server: its map, its papers, and its folder.
struct Here {
    map: MapState,
    papers: Papers,
}

impl Here {
    fn start(id: ServerId, dir: &Path) -> Here {
        let kept = Some(dir.to_path_buf());
        let map = MapState::load("eu1", Some(root().id()), BuildKind::Release, kept.clone());
        let papers = Papers::load(id, kept, &map);
        Here { map, papers }
    }

    /// Without files.
    fn new(id: ServerId) -> Here {
        let map = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
        let papers = Papers::load(id, None, &map);
        Here { map, papers }
    }

    fn take(&self, bundle: &Bundle) -> Taken {
        self.papers.take(&self.map, bundle, T0)
    }

    /// Asks `other` as the loop does.
    fn ask(&self, other: &Here) {
        let ask = |_, have: Have| async move {
            Ok::<_, String>(other.papers.newer_than(&other.map, &have))
        };
        futures::executor::block_on(ask_one(&self.papers, &self.map, 9, || T0, ask))
            .expect("an answer");
    }

    fn map_number(&self) -> u64 {
        self.map.memory().map_or(0, |held| held.epoch)
    }

    /// The numbers of the lists it holds, by server.
    fn numbers(&self) -> Vec<(ServerId, u64)> {
        let have = self.papers.have(&self.map);
        have.lists.iter().map(|(id, l)| (*id, l.number)).collect()
    }
}

/// What AzCtl gives a server: the maps that `key` signs, up to `epoch`, and `lists`.
fn from_azctl(key: &MapKey, map: &ClusterMap, lists: Vec<SignedDatabases>) -> Bundle {
    Bundle {
        keys: vec![vouched(key, T0)],
        map: Some(key.sign(map).expect("a map")),
        lists,
        rest: Rest::ThatIsAll,
    }
}

/// Three servers that work with the old databases, of whose lists each one knows all.
fn three(key: &MapKey, dirs: &Path) -> Vec<Here> {
    let lists = (1..=3).map(|id| databases(id, 1, "old.example.net", key));
    let bundle = from_azctl(key, &founding(), lists.collect());
    (1..=3)
        .map(|id| {
            let dir = dirs.join(id.to_string());
            std::fs::create_dir_all(&dir).expect("a folder");
            let here = Here::start(id, &dir);
            assert!(here.take(&bundle).brought_news());
            let list = here.papers.to_try().expect("its first list");
            here.papers.tried(&list, Tried::AllAnswer);
            here
        })
        .collect()
}

/// Databases that let everybody in, besides the ones whose address has `shut` in it.
struct Names {
    shut: Mutex<&'static str>,
    knocked: Mutex<Vec<String>>,
    used: Mutex<Vec<String>>,
}

impl Names {
    fn shut(name: &'static str) -> Names {
        Names {
            shut: Mutex::new(name),
            knocked: Mutex::default(),
            used: Mutex::default(),
        }
    }
}

impl Doors for Names {
    async fn knock(&self, _: Database, at: &OpenAddress) -> Knock {
        self.knocked.lock().unwrap().push(at.url.clone());
        let shut = *self.shut.lock().unwrap();
        if !shut.is_empty() && at.url.contains(shut) {
            Knock::Not("no answer".to_string())
        } else {
            Knock::LetIn
        }
    }

    async fn use_from_now_on(&self, places: &BTreeMap<Database, OpenPlace>) -> Result<(), String> {
        let urls = places.values().map(|place| match place {
            OpenPlace::OnServer { file } => file.clone(),
            OpenPlace::Remote { at, .. } => at.url.clone(),
        });
        *self.used.lock().unwrap() = urls.collect();
        Ok(())
    }
}

fn entered(here: &Here, doors: &Names) -> Entered {
    let unseal = unseal_of(here.papers.me);
    futures::executor::block_on(enter(&here.papers, unseal, doors))
}

/// One of the new databases does not let the server in. It goes on with the old ones, says which one it is, and changes over as soon
/// as that one answers.
#[test]
fn a_server_changes_over_when_every_new_database_lets_it_in() {
    let key = map_key(0);
    let here = Here::new(1);
    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 1, "a.example.net", &key)],
    ));
    let doors = Names::shut("");
    assert_eq!(entered(&here, &doors), Entered::With { number: 1 });
    let before = doors.used.lock().unwrap().clone();
    assert!(before.iter().all(|url| url.ends_with("a.example.net")));

    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 2, "b.example.net", &key)],
    ));
    *doors.shut.lock().unwrap() = "fleet.b.";
    let Entered::Stayed(shut) = entered(&here, &doors) else {
        panic!("it changed over to a database that does not let it in");
    };
    let names: Vec<_> = shut.iter().map(|(db, _)| db.name()).collect();
    assert_eq!(names, ["fleet"]);
    assert_eq!(*doors.used.lock().unwrap(), before);
    assert_eq!(
        here.papers.held(),
        HeldList::Refused {
            uses: 1,
            offered: 2,
            databases: vec!["fleet".to_string()]
        }
    );

    *doors.shut.lock().unwrap() = "";
    assert_eq!(entered(&here, &doors), Entered::With { number: 2 });
    let now = doors.used.lock().unwrap().clone();
    assert!(now.iter().all(|url| url.ends_with("b.example.net")));
    assert_eq!(entered(&here, &doors), Entered::NoNewList);
}

/// A list that was sealed to another server's key opens for nobody here, so no address gets a token.
#[test]
fn a_list_that_this_server_cannot_open_sends_no_token_anywhere() {
    let key = map_key(0);
    let here = Here::new(1);
    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 1, "a.example.net", &key)],
    ));
    let doors = Names::shut("");
    let told = futures::executor::block_on(enter(&here.papers, unseal_of(2), &doors));
    assert!(matches!(told, Entered::Stayed(_)), "{told:?}");
    assert!(doors.knocked.lock().unwrap().is_empty());
    assert!(doors.used.lock().unwrap().is_empty());
}

/// After a restart the databases are asked at the addresses of the list, not at the one that node.toml had on the first day.
#[test]
fn after_a_restart_the_list_in_use_is_in_use_again() {
    let dir = tempfile::tempdir().expect("a folder");
    let key = map_key(0);
    {
        let here = Here::start(1, dir.path());
        here.take(&from_azctl(
            &key,
            &founding(),
            vec![databases(1, 1, "a.example.net", &key)],
        ));
        entered(&here, &Names::shut(""));
    }
    let here = Here::start(1, dir.path());
    let doors = Names::shut("");
    let told = futures::executor::block_on(enter_again(&here.papers, unseal_of(1), &doors));
    assert_eq!(told, Ok(Entered::With { number: 1 }));
    let used = doors.used.lock().unwrap().clone();
    assert!(!used.is_empty() && used.iter().all(|url| url.ends_with("a.example.net")));
}

/// The operator moves the databases and ends the old ones. AzCtl reaches only server 1, and no control database answers any more.
#[test]
fn the_database_is_gone_and_every_server_finds_the_new_one() {
    let dirs = tempfile::tempdir().expect("a folder");
    let key = map_key(0);
    let servers = three(&key, dirs.path());
    let [one, two, three] = servers.as_slice() else {
        panic!("three servers");
    };
    let lists = (1..=3).map(|id| databases(id, 2, "new.example.org", &key));
    let next = founding().successor(T0);
    let taken = one.take(&from_azctl(&key, &next, lists.collect()));
    assert_eq!(
        taken.lists,
        [TakenList::New, TakenList::New, TakenList::New]
    );

    two.ask(one);
    // server 3 never speaks with server 1
    three.ask(two);
    for (id, here) in (1..).zip(&servers) {
        assert_eq!(here.map_number(), 2, "server {id}");
        assert_eq!(here.numbers(), [(1, 2), (2, 2), (3, 2)], "server {id}");
        let list = here.papers.to_try().expect("the new list of this server");
        assert_eq!(list.server(), id);
        assert!(list
            .addresses()
            .all(|(_, url)| url.ends_with("new.example.org")));
        // until its databases have answered it says that it works with the first list
        assert_eq!(here.papers.held(), HeldList::Uses { number: 1 });
        here.papers.tried(&list, Tried::AllAnswer);
        assert_eq!(here.papers.held(), HeldList::Uses { number: 2 });
        assert!(here.papers.to_try().is_none());
    }
    // then nobody has news for anybody
    let quiet = two
        .papers
        .newer_than(&two.map, &three.papers.have(&three.map));
    assert_eq!(quiet, Bundle::default());
}

/// A server that somebody took over brings the papers of last week, changed ones, and ones that a key of his own signed.
#[test]
fn a_peer_that_sends_an_old_list_changes_nothing() {
    let dirs = tempfile::tempdir().expect("a folder");
    let key = map_key(0);
    let servers = three(&key, dirs.path());
    let one = servers.first().expect("server 1");
    let next = founding().successor(T0);
    let new = |id| databases(id, 2, "new.example.org", &key);
    one.take(&from_azctl(&key, &next, vec![new(1), new(2), new(3)]));
    let before = one.papers.have(&one.map);

    let old = databases(1, 1, "old.example.net", &key);
    let taken = one.take(&from_azctl(&key, &founding(), vec![old]));
    assert_eq!(taken.map, Some(Offered::Older));
    assert_eq!(taken.lists, [TakenList::Known]);
    assert!(!taken.brought_news());

    let changed = SignedDatabases {
        body: new(1).body.replace("new.example.org", "his.example.com"),
        ..new(1)
    };
    let his = databases(1, 9, "his.example.com", &map_key_of(&root_of(9), 0, 9));
    let taken = one.take(&Bundle {
        lists: vec![changed, his],
        ..Bundle::default()
    });
    assert_eq!(
        taken.lists,
        [
            TakenList::Refused(NotTaken::BadSignature { gen: 0 }),
            TakenList::Refused(NotTaken::BadSignature { gen: 0 })
        ]
    );
    assert_eq!(one.papers.have(&one.map), before);
}

/// Two computers of the operator make list 2 at the same time. The first one that a server hears of stays.
#[test]
fn two_lists_with_one_number_are_told_and_change_nothing() {
    let key = map_key(0);
    let here = Here::new(1);
    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 2, "a.example.net", &key)],
    ));
    let other = databases(1, 2, "b.example.net", &key);
    let theirs = Here::new(2);
    theirs.take(&from_azctl(&key, &founding(), vec![other.clone()]));
    // each sees by the marks that the other one has something else
    let bundle = theirs
        .papers
        .newer_than(&theirs.map, &here.papers.have(&here.map));
    assert_eq!(bundle.lists, [other]);
    let taken = here.take(&bundle);
    assert_eq!(taken.lists, [TakenList::TwoOfOneNumber]);
    let list = here.papers.to_try().expect("the first one");
    assert!(list
        .addresses()
        .all(|(_, url)| url.ends_with("a.example.net")));
}

/// The new databases do not answer: the server says so in its report, goes on with the old list, and tries again later.
#[test]
fn a_list_whose_databases_do_not_answer_is_not_used() {
    let key = map_key(0);
    let here = Here::new(1);
    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 1, "a.example.net", &key)],
    ));
    assert_eq!(here.papers.held(), HeldList::None, "it has only read it");
    let first = here.papers.to_try().expect("list 1");
    here.papers.tried(&first, Tried::AllAnswer);

    here.take(&from_azctl(
        &key,
        &founding(),
        vec![databases(1, 2, "b.example.net", &key)],
    ));
    let second = here.papers.to_try().expect("list 2");
    here.papers
        .tried(&second, Tried::Silent(vec!["fleet".to_string()]));
    assert_eq!(
        here.papers.held(),
        HeldList::Refused {
            uses: 1,
            offered: 2,
            databases: vec!["fleet".to_string()]
        }
    );
    assert_eq!(here.papers.used().map(|l| l.number()), Some(1));
    let again = here.papers.to_try().expect("the next round tries it again");
    here.papers.tried(&again, Tried::AllAnswer);
    assert_eq!(here.papers.held(), HeldList::Uses { number: 2 });
}

/// The server starts anew while a new list was not tried yet. It begins with the one it used, and knows the newer one.
#[test]
fn a_restart_keeps_the_list_in_use_and_the_newest_one() {
    let dir = tempfile::tempdir().expect("a folder");
    let key = map_key(0);
    {
        let here = Here::start(1, dir.path());
        here.take(&from_azctl(
            &key,
            &founding(),
            vec![databases(1, 1, "a.example.net", &key)],
        ));
        let list = here.papers.to_try().expect("list 1");
        here.papers.tried(&list, Tried::AllAnswer);
        here.take(&from_azctl(
            &key,
            &founding(),
            vec![databases(1, 2, "b.example.net", &key)],
        ));
    }
    let here = Here::start(1, dir.path());
    assert_eq!(here.papers.used().map(|l| l.number()), Some(1));
    assert_eq!(here.papers.to_try().map(|l| l.number()), Some(2));

    // a disk that changed one address in the file: that list is no list, and the others bring it again
    let path = dir.path().join(LISTS_FILE);
    let text = std::fs::read_to_string(&path).expect("the file");
    std::fs::write(&path, text.replace("b.example.net", "c.example.net")).expect("a write");
    let here = Here::start(1, dir.path());
    assert_eq!(here.papers.used().map(|l| l.number()), Some(1));
    assert!(here.papers.to_try().is_none());
}

/// The map key was replaced. The same list signed by the new key goes on to servers that do not have it yet, and nobody tries his
/// databases again.
#[test]
fn a_list_that_a_later_key_signed_again_takes_the_place_of_the_first() {
    let (key, next) = (map_key(0), map_key(1));
    let here = Here::new(1);
    let list = databases(1, 1, "a.example.net", &key);
    here.take(&from_azctl(&key, &founding(), vec![list]));
    let used = here.papers.to_try().expect("list 1");
    here.papers.tried(&used, Tried::AllAnswer);

    let bundle = Bundle {
        keys: vec![vouched(&key, T0), vouched(&next, T0)],
        lists: vec![used.sign_again(&next).expect("signs")],
        ..Bundle::default()
    };
    assert_eq!(here.take(&bundle).lists, [TakenList::SignedAgain]);
    assert!(here.papers.to_try().is_none());
    assert_eq!(here.papers.held(), HeldList::Uses { number: 1 });
    let used = here.papers.used().expect("list 1");
    assert_eq!(used.signed().key_gen, 1);
}

/// More lists than one answer has room for come with the next answers.
#[test]
fn what_does_not_fit_in_one_answer_comes_with_the_next() {
    let key = map_key(0);
    let full = Here::new(1);
    let list = |id| databases(id, 1, "a.example.net", &key);
    let lists = vec![list(1), list(2), list(3)];
    let room = lists[0].body.len() * 3 / 2;
    full.take(&from_azctl(&key, &founding(), lists));

    let empty = Here::new(2);
    let answers = RefCell::new(Vec::new());
    let ask = |_, have: Have| {
        let bundle = full.papers.newer_within(&full.map, &have, room);
        answers.borrow_mut().push(bundle.lists.len());
        async move { Ok::<_, String>(bundle) }
    };
    futures::executor::block_on(ask_one(&empty.papers, &empty.map, 1, || T0, ask))
        .expect("answers");
    assert_eq!(empty.numbers(), [(1, 1), (2, 1), (3, 1)]);
    assert_eq!(empty.map_number(), 1);
    assert!(answers.borrow().iter().all(|lists| *lists <= 1));
}

/// The list of a server that the operator removed is not kept and not handed on.
#[test]
fn the_list_of_a_removed_server_goes() {
    let key = map_key(0);
    let here = Here::new(1);
    let lists = vec![
        databases(1, 1, "a.example.net", &key),
        databases(3, 1, "a.example.net", &key),
    ];
    here.take(&from_azctl(&key, &founding(), lists.clone()));
    assert_eq!(here.numbers(), [(1, 1), (3, 1)]);

    let mut next = founding().successor(T0);
    for s in next.servers.iter_mut().filter(|s| s.id == 3) {
        s.state = ServerState::Removed;
    }
    let taken = here.take(&from_azctl(&key, &next, lists));
    assert_eq!(taken.lists, [TakenList::Known, TakenList::ServerIsGone]);
    assert_eq!(here.numbers(), [(1, 1)]);
}
