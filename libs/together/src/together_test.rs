//! People in one process: a folder for the document, and connections that are a list of messages.

use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use azlin_doc_sync::{Attrs, Kind, Owner, Refused};
use azlin_space_kit::{Host, Role as SpaceRole, Service, ServiceFolder};
use azul_storage::{keyring::MemoryKeyring, meta::RestoreSource, testing::TempDir};

use super::*;
use crate::Folder;

fn host(root: &std::path::Path, own: &std::path::Path, name: &str) -> Host {
    let service = format!("folder:{}", root.display());
    Host {
        drive: Arc::new(ServiceFolder::new(root)),
        keyring: Arc::new(MemoryKeyring::new()),
        state: own.join("space"),
        service: service.clone(),
        device: name.to_string(),
        cache: None,
        // gate:restore-none allow: a folder has no token server to ask [X-DELTA-AZDRIVE-SYNC-3]
        restore: RestoreSource::none("a test's folder has no token server to ask"),
        link_base: service,
        recheck: std::time::Duration::ZERO,
    }
}

struct Site {
    it: Option<Together>,
    node: [u8; 32],
    up: bool,
    /// The program stands still, or ended without a word: its connections are there for the others.
    asleep: bool,
    is_offline: bool,
}

struct World {
    root: TempDir,
    own: TempDir,
    sites: Vec<Site>,
    /// (handle, from, to); a handle is the same number at both ends.
    wires: Vec<(u64, usize, usize)>,
    next: u64,
    on_way: VecDeque<(u64, usize, Vec<u8>)>,
    /// One message in so many is lost.
    lost: u64,
    seed: u64,
    /// The clock of the connections is so far ahead (ms).
    ahead: u64,
}

fn body() -> Place2 {
    azlin_doc_sync::Place::new(Owner::Root, Kind::Text, "body")
}
type Place2 = azlin_doc_sync::Place;

impl World {
    fn new() -> World {
        World {
            root: TempDir::new("together-drive"),
            own: TempDir::new("together-own"),
            sites: Vec::new(),
            wires: Vec::new(),
            next: 1,
            on_way: VecDeque::new(),
            lost: 0,
            seed: 1,
            ahead: 0,
        }
    }

    fn own(&self, name: &str) -> PathBuf {
        self.own.path().join(name)
    }

    fn add(&mut self, setup: Setup, name: &str) -> usize {
        let files = Folder::new(&self.own(name)).unwrap();
        let mut it = Together::open(setup, name, Box::new(files)).unwrap();
        let node = [self.sites.len() as u8 + 1; 32];
        it.ready(Place { node: hex(&node), relay: None });
        self.sites.push(Site { it: Some(it), node, up: true, asleep: false, is_offline: false });
        self.sites.len() - 1
    }

    fn round(&mut self) {
        let now = wall_ms() + self.ahead;
        for n in 0..self.sites.len() {
            if self.sites[n].asleep {
                continue;
            }
            let Some(it) = &mut self.sites[n].it else { continue };
            self.sites[n].is_offline = matches!(it.tick(now).standing, Standing::Offline(_));
            let Some(it) = &mut self.sites[n].it else { continue };
            let (out, dials, hangups) = (it.take_out(), it.take_dials(), it.take_hangups());
            for send in out {
                self.seed = self.seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                if self.lost > 0 && (self.seed >> 33) % self.lost == 0 {
                    continue;
                }
                if let Some((_, a, b)) = self.wires.iter().find(|w| w.0 == send.handle) {
                    self.on_way.push_back((send.handle, if *a == n { *b } else { *a }, send.bytes.to_vec()));
                }
            }
            for handle in hangups {
                self.cut(handle);
            }
            for place in dials {
                let there = |s: &Site| s.up && s.it.is_some() && hex(&s.node) == place.node;
                if let Some(to) = self.sites.iter().position(there).filter(|_| self.sites[n].up) {
                    let handle = self.next;
                    self.next += 1;
                    self.wires.push((handle, n, to));
                    let (from_node, to_node) = (self.sites[n].node, self.sites[to].node);
                    self.sites[n].it.as_mut().unwrap().connected(handle, to_node, now);
                    self.sites[to].it.as_mut().unwrap().connected(handle, from_node, now);
                }
            }
        }
        while let Some((handle, to, bytes)) = self.on_way.pop_front() {
            if let (true, Some(it)) = (self.wires.iter().any(|w| w.0 == handle) && !self.sites[to].asleep, &mut self.sites[to].it) {
                it.message(handle, &bytes, now);
            }
        }
    }

    fn cut(&mut self, handle: u64) {
        if let Some(at) = self.wires.iter().position(|w| w.0 == handle) {
            let (_, a, b) = self.wires.remove(at);
            for n in [a, b] {
                if let Some(it) = &mut self.sites[n].it {
                    it.disconnected(handle);
                }
            }
        }
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut World) -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done(self) {
            assert!(std::time::Instant::now() < end, "not in a minute: {what}: {:?}", (0..self.sites.len()).map(|n| self.text(n)).collect::<Vec<_>>());
            self.round();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn it(&mut self, n: usize) -> &mut Together {
        self.sites[n].it.as_mut().unwrap()
    }

    fn text(&self, n: usize) -> Option<String> {
        let doc = self.sites[n].it.as_ref()?.document()?;
        Some(doc.read().texts.get("body").map(|b| b.iter().map(|b| b.text()).collect::<Vec<_>>().join("|")).unwrap_or_default())
    }

    fn type_in(&mut self, n: usize, at: u64, text: &str) -> Result<(), Refused> {
        let it = self.it(n);
        let replica = it.replica().expect("it is open");
        replica.edit(wall_ms(), true, |e| e.text(&body(), at, text, &Attrs::default()))?;
        let spot = replica.spot(&body(), at + text.chars().count() as u64, at + text.chars().count() as u64);
        it.set_spot(spot, true);
        Ok(())
    }

    /// Types it at the beginning, as soon as the document is there.
    fn type_in_when_open(&mut self, n: usize, text: &str) {
        self.until("the document is open", |w| w.it(n).document().is_some() && w.it(n).is_read());
        self.type_in(n, 0, text).unwrap();
    }

    fn all_have(&mut self, text: &str, who: &[usize]) {
        let who = who.to_vec();
        self.until(text, |w| who.iter().all(|n| w.text(*n).as_deref() == Some(text)));
    }
}

/// Anna's drive with a space, and Ben with a role in it.
fn members(w: &World, ben: SpaceRole) -> (Service, Service) {
    let anna = Service::connect(host(w.root.path(), &w.own("a"), "Anna"), "Anna").unwrap();
    let space = anna.space("team", true).unwrap();
    let code = anna.invite_member("Ben").unwrap();
    let ben_there = Service::join(host(w.root.path(), &w.own("b"), "Ben"), &code).unwrap();
    space.grant("Ben", ben).unwrap();
    (anna, ben_there)
}

fn on_drive(service: &Service) -> Setup {
    let service = service.clone();
    Setup::Drive(Box::new(move || service.space("team", false)?.document("letter")))
}

#[test]
fn two_members_type_at_once_and_each_undoes_only_their_own() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.lost = 10;
    w.until("both are there and see each other", |w| !w.it(a).others().is_empty() && !w.it(b).others().is_empty());
    assert_eq!(w.it(a).others()[0].name, "Ben");
    w.type_in(a, 0, "Hello ").unwrap();
    w.all_have("Hello ", &[a, b]);
    w.type_in(b, 6, "world").unwrap();
    w.type_in(a, 6, "dear ").unwrap();
    w.until("the same", |w| w.text(a) == w.text(b) && w.text(a).is_some_and(|t| t.len() == 16));
    let caret = |w: &mut World| match w.it(a).others().first().map(|o| o.cursor.clone()) {
        Some(Cursor::Text { caret, .. }) => caret as usize,
        _ => 0,
    };
    w.until("ben's caret stands behind his word", |w| {
        let text = w.text(a).unwrap();
        caret(w) == text.find("world").unwrap() + 5
    });
    assert!(w.it(b).replica().unwrap().undo(wall_ms()));
    w.all_have("Hello dear ", &[a, b]);
    // Into the log, and a third device that opens it later has the same.
    w.until("all is in the log", |w| w.it(a).document().unwrap().is_saved() && w.it(b).document().unwrap().is_saved());
    w.sites[a].it = None;
    w.sites[b].it = None;
    w.wires.clear();
    let c = w.add(on_drive(&ben), "c");
    w.all_have("Hello dear ", &[c]);
}

#[test]
fn a_window_can_say_whose_copy_it_shows_and_which_links_are_open() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.until("both are there", |w| !w.it(a).others().is_empty() && !w.it(b).others().is_empty());
    let (her, him) = (w.it(a).me().unwrap(), w.it(b).me().unwrap());
    let makers = [her, him, Person([9; 16])].map(|person| w.it(a).maker(person));
    assert_eq!(makers, [Maker::Me, Maker::Member("Ben".into()), Maker::Unknown]);
    assert_eq!(w.it(a).links(), []);
    let until = 4_000_000_000;
    w.it(a).change_rights(move |doc| doc.make_link(Right::Comment, until).map(|_| ()));
    w.until("the link is in the list", |w| w.it(a).links().iter().any(|link| (link.right, link.until) == (Right::Comment, until)));
    let id = w.it(a).links()[0].id.clone();
    w.it(a).change_rights(move |doc| doc.stop_link(&id));
    w.until("it is stopped", |w| w.it(a).links().is_empty());
}

#[test]
fn offline_and_killed_loses_nothing_and_a_reader_and_whoever_is_put_out_change_nothing() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.until("both are there", |w| !w.it(a).others().is_empty() && !w.it(b).others().is_empty());
    w.type_in(a, 0, "one ").unwrap();
    w.all_have("one ", &[a, b]);
    // Ben has no connection, writes, and is killed before anybody hears of it.
    w.sites[b].up = false;
    for handle in w.wires.iter().map(|x| x.0).collect::<Vec<_>>() {
        w.cut(handle);
    }
    w.type_in(b, 4, "two ").unwrap();
    w.it(b).tick(wall_ms());
    std::mem::forget(w.sites[b].it.take());
    w.type_in(a, 0, "zero ").unwrap();
    let setup = on_drive(&ben);
    let files = Folder::new(&w.own("b")).unwrap();
    let mut again = Together::open(setup, "b", Box::new(files)).unwrap();
    assert!(again.document().is_some(), "his own copy is there at once");
    again.ready(Place { node: hex(&w.sites[b].node), relay: None });
    w.sites[b] = Site { it: Some(again), up: true, ..w.sites[b] };
    w.all_have("zero one two ", &[a, b]);
    w.until("his words are in the log", |w| w.it(b).document().unwrap().is_saved());
    // He may only read from now on.
    let space = anna.space("team", false).unwrap();
    space.grant("Ben", SpaceRole::Viewer).unwrap();
    w.it(a).change_rights(|_| Ok(()));
    w.until("he hears of it", |w| w.it(b).tick(wall_ms()).right == Some(Right::Read));
    assert_eq!(w.type_in(b, 0, "no"), Err(Refused::NotAllowed));
    space.revoke("Ben").unwrap();
    w.it(a).change_rights(|_| Ok(()));
    // (That his caret is gone says nothing: it went with the right to write.)
    w.until("he is put out", |w| w.it(a).connected_to().is_empty());
    w.type_in(a, 0, "minus ").unwrap();
    w.all_have("minus zero one two ", &[a]);
    for _ in 0..200 {
        w.round();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(w.text(b).as_deref(), Some("zero one two "), "and reads nothing new");
}

#[test]
fn join_me_a_guest_writes_through_the_host_and_is_gone_when_the_link_is_stopped() {
    let mut w = World::new();
    let anna = Service::connect(host(w.root.path(), &w.own("a"), "Anna"), "Anna").unwrap();
    anna.space("team", true).unwrap();
    let a = w.add(on_drive(&anna), "a");
    let (tell, links) = channel();
    w.it(a).change_rights(move |doc| {
        for right in [Right::Edit, Right::Read] {
            let _ = tell.send(doc.make_link(right, 0)?);
        }
        Ok(())
    });
    w.until("anna is there", |w| w.it(a).document().is_some());
    w.type_in(a, 0, "hers ").unwrap();
    let (edit, read) = (links.recv().unwrap(), links.recv().unwrap());
    let place = Place { node: hex(&w.sites[a].node), relay: None };
    let invited = |link: &azlin_space_kit::DocumentLink, n: u8| Setup::Invited {
        secret: link.secret.to_string(),
        places: vec![place.clone()],
        guest: [n; 16],
    };
    w.lost = 12;
    let (g, r) = (w.add(invited(&edit, 1), "Gast"), w.add(invited(&read, 2), "Leser"));
    w.all_have("hers ", &[a, g, r]);
    w.until("the guests see each other", |w| w.it(g).others().len() == 2 && w.it(r).others().len() == 2);
    w.type_in(g, 5, "mine").unwrap();
    assert_eq!(w.type_in(r, 0, "no"), Err(Refused::NotAllowed));
    w.all_have("hers mine", &[a, g, r]);
    let names: Vec<(String, bool)> = w.it(a).others().into_iter().map(|o| (o.name, o.guest)).collect();
    assert!(names.contains(&("Gast".into(), true)) && names.contains(&("Leser".into(), true)), "{names:?}");
    w.until("the guest's line is in the log", |w| w.it(g).document().unwrap().is_saved());
    let id = edit.id.clone();
    w.it(a).change_rights(move |doc| doc.stop_link(&id));
    w.until("the guest is put out, by the reader too", |w| w.it(a).others().len() == 1 && w.it(r).others().len() == 1);
    w.type_in(a, 0, "now ").unwrap();
    w.all_have("now hers mine", &[a, r]);
    assert_eq!(w.text(g).as_deref(), Some("hers mine"));
}

#[test]
fn a_guest_hears_soon_that_the_host_is_silent_and_at_once_who_is_back() {
    let mut w = World::new();
    let anna = Service::connect(host(w.root.path(), &w.own("a"), "Anna"), "Anna").unwrap();
    anna.space("team", true).unwrap();
    let a = w.add(on_drive(&anna), "Anna");
    let (tell, links) = channel();
    w.it(a).change_rights(move |doc| {
        let _ = tell.send(doc.make_link(Right::Edit, 0)?);
        Ok(())
    });
    w.until("anna is there", |w| w.it(a).document().is_some());
    let places = vec![Place { node: hex(&w.sites[a].node), relay: None }];
    let g = w.add(Setup::Invited { secret: links.recv().unwrap().secret.to_string(), places, guest: [1; 16] }, "Gast");
    let sees = |w: &mut World, n: usize, name: &str| w.it(n).others().iter().any(|o| o.name == name);
    w.until("both see each other", |w| sees(w, a, "Gast") && sees(w, g, "Anna"));
    let for_secs = |w: &mut World, secs: u64| {
        for _ in 0..secs {
            w.ahead += 1_000;
            w.round();
        }
    };
    // Nobody types: each says now and then that it is there.
    for_secs(&mut w, 60);
    assert!(!w.sites[g].is_offline);
    w.sites[a].asleep = true;
    // (Its last word may be five seconds old.)
    for_secs(&mut w, SILENT_MS / 1_000 - 6);
    assert!(!w.sites[g].is_offline);
    for_secs(&mut w, 8);
    assert!(w.sites[g].is_offline && !w.wires.is_empty(), "the connection stays: a phone may only sleep");
    w.sites[a].asleep = false;
    for_secs(&mut w, 6);
    assert!(!w.sites[g].is_offline);
    // On a new connection the name comes soon, also from somebody who said it long ago.
    w.it(a).names = 25;
    for (wire, ..) in w.wires.clone() {
        w.cut(wire);
    }
    assert!(!sees(&mut w, g, "Anna"));
    w.until("the host is there again", |w| w.it(g).others().len() == 1);
    for_secs(&mut w, 6);
    assert!(sees(&mut w, g, "Anna"));
}

#[test]
fn who_starts_again_hears_the_others_while_the_connection_of_before_still_stands() {
    let mut w = World::new();
    let anna = Service::connect(host(w.root.path(), &w.own("a"), "Anna"), "Anna").unwrap();
    anna.space("team", true).unwrap();
    let a = w.add(on_drive(&anna), "Anna");
    let (tell, links) = channel();
    w.it(a).change_rights(move |doc| {
        let _ = tell.send(doc.make_link(Right::Edit, 0)?);
        Ok(())
    });
    w.until("anna is there", |w| w.it(a).document().is_some());
    w.type_in(a, 0, "hers").unwrap();
    let secret = links.recv().unwrap().secret.to_string();
    let place = Place { node: hex(&w.sites[a].node), relay: None };
    let invited = || Setup::Invited { secret: secret.clone(), places: vec![place.clone()], guest: [1; 16] };
    let g = w.add(invited(), "Gast");
    w.all_have("hers", &[a, g]);
    w.until("both know each other", |w| w.it(a).connected_to().len() == 1 && w.it(g).connected_to().len() == 1);
    // His program ends without a word and begins again; nobody tells anna that the connection of before leads nowhere.
    std::mem::forget(w.sites[g].it.take());
    let files = Folder::new(&w.own("Gast")).unwrap();
    let mut again = Together::open(invited(), "Gast", Box::new(files)).unwrap();
    again.ready(Place { node: hex(&w.sites[g].node), relay: None });
    w.sites[g].it = Some(again);
    w.until("he is there twice", |w| {
        w.it(a).connected_to().len() == 2 && w.it(g).connected_to().len() == 1 && w.text(g).as_deref() == Some("hers")
    });
    let for_secs = |w: &mut World, secs: u64| {
        for _ in 0..secs {
            w.ahead += 1_000;
            w.round();
        }
    };
    for_secs(&mut w, LATER_MS / 1_000 + 5);
    w.type_in(a, 0, "new ").unwrap();
    // (Too soon for the next look at the log.)
    for_secs(&mut w, 2);
    assert_eq!(w.text(g).as_deref(), Some("new hers"));
}

#[test]
fn a_guest_who_was_away_while_the_key_changed_comes_back_to_the_same_text() {
    let mut w = World::new();
    let anna = Service::connect(host(w.root.path(), &w.own("a"), "Anna"), "Anna").unwrap();
    anna.space("team", true).unwrap();
    let a = w.add(on_drive(&anna), "a");
    let (tell, links) = channel();
    w.it(a).change_rights(move |doc| {
        for _ in 0..2 {
            let _ = tell.send(doc.make_link(Right::Edit, 0)?);
        }
        Ok(())
    });
    w.until("anna is there", |w| w.it(a).document().is_some());
    w.type_in(a, 0, "one ").unwrap();
    let (first, second) = (links.recv().unwrap(), links.recv().unwrap());
    let place = Place { node: hex(&w.sites[a].node), relay: None };
    let invited = |link: &azlin_space_kit::DocumentLink, n: u8| Setup::Invited {
        secret: link.secret.to_string(),
        places: vec![place.clone()],
        guest: [n; 16],
    };
    w.lost = 20;
    let (g, other) = (w.add(invited(&first, 1), "Gast"), w.add(invited(&second, 2), "Anderer"));
    w.all_have("one ", &[a, g, other]);
    w.sites[g].up = false;
    for handle in w.wires.iter().filter(|x| x.1 == g || x.2 == g).map(|x| x.0).collect::<Vec<_>>() {
        w.cut(handle);
    }
    for n in 0..30 {
        w.type_in(g, 4 + n, "g").unwrap();
        w.type_in(a, 0, "a").unwrap();
        w.type_in(other, 0, "o").unwrap();
        for _ in 0..20 {
            w.round();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    w.until("the others' lines are in the log", |w| w.it(other).document().unwrap().is_saved());
    let id = second.id.clone();
    w.it(a).change_rights(move |doc| doc.stop_link(&id));
    w.sites[g].up = true;
    w.until("the same", |w| w.text(a) == w.text(g) && w.text(g).is_some_and(|t| t.len() == 94));
    w.until("all is in the log", |w| w.it(g).document().unwrap().is_saved() && w.it(a).document().unwrap().is_saved());
    w.until("whose link is over hears it", |w| w.it(other).tick(wall_ms()).right.is_none());
}

#[test]
fn a_long_document_opens_from_a_snapshot_and_goes_on() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let a = w.add(on_drive(&anna), "a");
    w.until("anna is there", |w| w.it(a).document().is_some());
    // (A page has 8 lines here, and a snapshot is made after 12.)
    for n in 0..45u64 {
        w.type_in(a, n, "x").unwrap();
        w.it(a).hurry();
        w.until("the line", |w| w.it(a).document().unwrap().is_saved());
    }
    let whole = "x".repeat(45);
    let lines = w.it(a).document().unwrap().line();
    assert!(lines > 45, "with the snapshots: {lines}");
    // A file that somebody put there who may only read: it says it covers a million lines.
    let doc = |s: &Service| s.space("team", false).unwrap().document("letter").unwrap();
    let mut there = doc(&anna);
    there.put_snapshot(&format!("{:012}-3-{}", 1_000_000, "ab".repeat(32)), b"none").unwrap();
    there.put_snapshot(&format!("{:012}-3-{}", 44, "cd".repeat(32)), b"none").unwrap();
    assert!(there.snapshots().unwrap().len() >= 2, "the one of lines that are there is listed");
    assert!(!there.snapshots().unwrap().iter().any(|n| n.starts_with("000001000000")));
    let b = w.add(on_drive(&ben), "b");
    w.all_have(&whole, &[b]);
    w.type_in(b, 45, "!").unwrap();
    w.all_have(&format!("{whole}!"), &[a, b]);
    w.until("it goes into the log", |w| w.it(b).document().unwrap().is_saved());
    // Away for long, and back with something of one's own.
    w.sites[b].up = false;
    for handle in w.wires.iter().map(|x| x.0).collect::<Vec<_>>() {
        w.cut(handle);
    }
    std::mem::forget(w.sites[b].it.take());
    for n in 0..30u64 {
        w.type_in(a, 46 + n, "y").unwrap();
        w.it(a).hurry();
        w.until("the line", |w| w.it(a).document().unwrap().is_saved());
    }
    let files = Folder::new(&w.own("b")).unwrap();
    let again = Together::open(on_drive(&ben), "b", Box::new(files)).unwrap();
    w.sites[b] = Site { it: Some(again), up: true, ..w.sites[b] };
    let node = hex(&w.sites[b].node);
    w.it(b).ready(Place { node, relay: None });
    w.type_in(b, 0, "back ").unwrap();
    w.all_have(&format!("back {whole}!{}", "y".repeat(30)), &[a, b]);
}

#[test]
fn a_link_that_was_stopped_is_stopped_also_when_the_document_is_closed_at_once() {
    let mut w = World::new();
    let (anna, _) = members(&w, SpaceRole::Editor);
    let a = w.add(on_drive(&anna), "a");
    let (tell, links) = channel();
    w.it(a).change_rights(move |doc| {
        let _ = tell.send(doc.make_link(Right::Edit, 0)?);
        Ok(())
    });
    let link = links.recv().unwrap();
    w.it(a).change_rights(move |doc| doc.stop_link(&link.id));
    w.sites[a].it = None;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !anna.space("team", false).unwrap().document("letter").unwrap().links().is_empty() {
        assert!(std::time::Instant::now() < end, "it is still open");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn a_damaged_copy_is_kept_beside_and_shuts_nobody_out_of_the_document() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.until("both are there", |w| !w.it(a).others().is_empty() && !w.it(b).others().is_empty());
    w.type_in(b, 0, "one ").unwrap();
    w.all_have("one ", &[a, b]);
    w.until("it is in the log", |w| w.it(b).document().unwrap().is_saved());
    w.sites[b].it = None;
    for handle in w.wires.iter().map(|x| x.0).collect::<Vec<_>>() {
        w.cut(handle);
    }
    // (One of the two places may be damaged without harm: files_test.rs.)
    let places = [FILE_STEPS.to_string(), format!("{FILE_STEPS}.live")];
    let mut halves = Vec::new();
    for place in places.iter().map(|name| w.own("b").join(name)).filter(|place| place.exists()) {
        let whole = std::fs::read(&place).unwrap();
        std::fs::write(&place, &whole[..whole.len() / 2]).unwrap();
        halves.push((place.file_name().unwrap().to_owned(), whole.len() / 2));
    }
    assert!(!halves.is_empty());
    let files = Folder::new(&w.own("b")).unwrap();
    let again = Together::open(on_drive(&ben), "b", Box::new(files)).unwrap();
    w.sites[b] = Site { it: Some(again), up: true, ..w.sites[b] };
    let node = hex(&w.sites[b].node);
    w.it(b).ready(Place { node, relay: None });
    w.all_have("one ", &[a, b]);
    w.type_in(b, 4, "two ").unwrap();
    w.all_have("one two ", &[a, b]);
    let beside = std::fs::read_dir(w.own.path()).unwrap().map(|e| e.unwrap().path());
    let beside: Vec<PathBuf> = beside.filter(|p| p.to_string_lossy().contains("b-damaged-")).collect();
    assert_eq!(beside.len(), 1);
    for (name, length) in halves {
        assert_eq!(std::fs::read(beside[0].join(name)).unwrap().len(), length, "it is kept as it was");
    }
}

#[test]
fn when_the_lists_have_another_history_the_log_is_read_anew_and_no_word_is_lost() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.until("both are there", |w| !w.it(a).others().is_empty() && !w.it(b).others().is_empty());
    w.type_in(a, 0, "one ").unwrap();
    w.all_have("one ", &[a, b]);
    w.until("it is in the log", |w| w.it(a).document().unwrap().is_saved());
    w.type_in(b, 4, "two ").unwrap();
    let mut table = w.it(b).table.clone();
    table.history += 1;
    w.it(b).take_table(table);
    let anew = |w: &mut World| w.it(b).session.as_ref().unwrap().is_to_read_anew();
    assert!(anew(&mut w));
    w.type_in(a, 0, "zero ").unwrap();
    w.all_have("zero one two ", &[a, b]);
    w.until("it was read, and his words are in the log", |w| !anew(w) && w.it(b).document().unwrap().is_saved());
    w.type_in(b, 0, "minus ").unwrap();
    w.all_have("minus zero one two ", &[a, b]);
}

#[test]
fn a_copy_that_does_not_say_whose_it_is_is_none_that_may_go() {
    let dir = TempDir::new("together-left");
    let mut files = Folder::new(&dir.path().join("own")).unwrap();
    assert!(matches!(left_copy(&mut files), LeftCopy::Nothing));
    files.save(FILE_STEPS, b"steps").unwrap();
    assert!(matches!(left_copy(&mut files), LeftCopy::Unreadable(_)));
}

/// The files of the lines in the folder all share, in their order.
fn lines_of(w: &World) -> Vec<PathBuf> {
    fn below(at: &std::path::Path, all: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                below(&path, all);
            } else if path.extension().is_some_and(|end| end == "rec") && path.components().any(|part| part.as_os_str() == "d") {
                all.push(path);
            }
        }
    }
    let mut all = Vec::new();
    below(w.root.path(), &mut all);
    all.sort();
    all
}

/// Anna's words are in the log, and Ben has read them. Then another file lies where her line was, as when a program copies the folder between two computers
/// and keeps the file of the other one. Her program notices it by itself and writes the words into a new line, and whoever comes later reads them.
#[test]
fn words_whose_line_was_exchanged_on_the_drive_are_written_once_more() {
    let mut w = World::new();
    let (anna, ben) = members(&w, SpaceRole::Editor);
    let (a, b) = (w.add(on_drive(&anna), "a"), w.add(on_drive(&ben), "b"));
    w.type_in_when_open(a, "one ");
    w.all_have("one ", &[a, b]);
    w.until("it is in the log", |w| w.it(a).is_read() && w.it(a).document().unwrap().is_saved());
    let lines = lines_of(&w);
    std::fs::write(lines.last().unwrap(), b"another file").unwrap();
    w.until("the words are in a new line", |w| lines_of(w).len() > lines.len());
    let c = w.add(on_drive(&ben), "c");
    w.all_have("one ", &[a, b, c]);
}

/// Ben's proof is still looked at when this window gets a new endpoint, which counts its connections from 1 again. The answer about Ben names nobody else.
#[test]
fn an_answer_about_a_connection_that_is_gone_is_not_taken_for_the_next_one_with_its_number() {
    let mut w = World::new();
    let (anna, _ben) = members(&w, SpaceRole::Editor);
    let a = w.add(on_drive(&anna), "a");
    w.until("the document is open", |w| w.it(a).document().is_some() && w.it(a).is_read());
    let (news, from_worker) = channel();
    let it = w.it(a);
    let (by, person) = (it.me.unwrap(), it.person.unwrap().0);
    // (From here on the test says what the thread of the folder answers.)
    it.news = from_worker;
    let checked = |visit| News::Checked { visit, who: Some((by, person, Right::Edit)) };
    let now = wall_ms();
    it.connected(1, [7; 32], now);
    let first = it.peers[0].visit;
    it.all_disconnected();
    it.connected(1, [8; 32], now);
    let second = it.peers[0].visit;
    news.send(checked(first)).unwrap();
    news.send(News::Answer { visit: first, id: 5, answer: Answer::Nothing }).unwrap();
    it.hear_worker(now);
    assert!(it.connected_to().is_empty() && it.take_out().is_empty());
    news.send(checked(second)).unwrap();
    it.hear_worker(now);
    assert_eq!(it.connected_to().len(), 1);
}
