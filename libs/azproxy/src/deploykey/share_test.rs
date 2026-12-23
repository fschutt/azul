use std::{net::IpAddr, sync::Mutex};

use azul_crypto::rng::OsRng;
use azul_storage::{HttpCall, HttpReply, Transport};

use super::*;
use crate::{
    catchup::{self, CatchUp},
    deploykey::{
        bed::{live_on, proxy_of, Bed, CLOSED, NOW, WIDER},
        list::{sign as sign_list, May},
        owner::{new_key, next, Change, Wish},
        take::{grants, Done},
        Secret,
    },
    fixtures::HOST,
    proxylist::{self, Member, ProxyList},
    records::fingerprint,
};

const A: &str = "203.0.113.1";
const B: &str = "203.0.113.2";
const C: &str = "203.0.113.3";

/// Two servers of one network with the site; `asked` are the questions that one asks the other.
struct Two {
    bed: Bed,
    b: Store,
    asked: Mutex<Vec<String>>,
    off: Mutex<bool>,
}

/// The way from the server at `from` to the one that `to` is.
struct Way<'a> {
    two: &'a Two,
    from: &'static str,
    to: &'a Store,
}

impl Transport for Way<'_> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        if *self.two.off.lock().unwrap() {
            return Err("no route".to_string());
        }
        let path = format!("/{}", call.url.strip_prefix("http://").ok_or("not http")?.split_once('/').ok_or("no path")?.1);
        self.two.asked.lock().unwrap().push(path.rsplit('/').take(3).collect::<Vec<_>>().join(" "));
        let from: IpAddr = self.from.parse().unwrap();
        let answer = catchup::answer(self.to, &path, Some(from), &mut OsRng, NOW).ok_or("no answer")?;
        let body = match answer.body {
            crate::http::Body::Bytes(bytes) => bytes,
            _ => Vec::new(),
        };
        Ok(HttpReply { status: answer.status, headers: Vec::new(), body })
    }
}

impl Two {
    fn new() -> Two {
        let bed = Bed::new();
        let b = proxy_of(&bed.dir, "b", &bed.owner);
        bed.owner_puts_on(&b.ensure_site(HOST).unwrap(), 1, CLOSED);
        let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
        let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &bed.proxy, A), member("b", &b, B)] };
        let signed = proxylist::sign(&list, &bed.owner, NOW, &mut OsRng).unwrap();
        for store in [&bed.proxy, &b] {
            proxylist::accept(store, &signed, NOW).unwrap();
        }
        Two { bed, b, asked: Mutex::default(), off: Mutex::default() }
    }

    fn site_b(&self) -> Store {
        self.b.site(HOST).unwrap()
    }

    /// The next list, given to `to`, for the servers `servers`.
    fn give(&self, change: &Change, servers: &[&Store], to: &[&Store], now: u64) {
        let held = [&self.bed.proxy, &self.b].iter().filter_map(|store| list::held(&store.site(HOST).unwrap(), NOW).unwrap()).max_by_key(|keys| keys.serial);
        let ids: Vec<String> = servers.iter().map(|store| crate::control::proxy_fingerprint(store).unwrap()).collect();
        let keys = next(HOST, &ids, held.as_ref(), change, now).unwrap();
        let text = sign_list(&keys, &self.bed.owner, NOW, &mut OsRng).unwrap();
        for store in to {
            list::accept(store, &text, NOW).unwrap();
            take::settle(&store.site(HOST).unwrap(), &Limits::default(), NOW);
        }
    }

    fn key(&self, name: &str, may: May, to: &[&Store]) -> Secret {
        let (secret, add) = new_key(HOST, Wish::new(name, may), &mut OsRng).unwrap();
        self.give(&add, &[&self.bed.proxy, &self.b], to, NOW);
        secret
    }

    /// B looks at A, once.
    fn b_looks(&self) -> Vec<String> {
        CatchUp { store: &self.b, limits: &Limits::default(), transport: &Way { two: self, from: B, to: &self.bed.proxy } }.look(NOW)
    }

    fn a_looks(&self) -> Vec<String> {
        CatchUp { store: &self.bed.proxy, limits: &Limits::default(), transport: &Way { two: self, from: A, to: &self.b } }.look(NOW)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

#[test]
fn a_server_that_was_off_gets_the_keys_the_versions_and_the_previews() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy]);
    assert_eq!(two.bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    assert_eq!(two.bed.upload(&secret, Do::Preview, 3, CLOSED), Ok(Done::Preview));
    let lines = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 2, "{lines:?}");
    assert_eq!(grants(&two.site_b()), grants(&two.bed.site));
    assert!(lines.iter().any(|line| line.contains("deploy keys of site.example.org: taken")) && lines.iter().any(|line| line.contains("version 2 is live")), "{lines:?}");
    // The next look has nothing to ask for but what is new.
    two.asked();
    assert!(two.b_looks().is_empty());
    assert!(two.asked().iter().all(|question| !question.contains("deploys") && !question.contains("build")), "nothing new, no question");
}

#[test]
fn a_server_that_missed_the_version_of_the_owner_too_takes_that_one_first() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy]);
    // The owner lets more, and the key goes on from there: b has neither.
    two.bed.owner_puts(2, WIDER);
    assert_eq!(two.bed.upload(&secret, Do::Live, 3, WIDER), Ok(Done::Live));
    for version in 4..8 {
        assert_eq!(two.bed.upload(&secret, Do::Live, version, WIDER), Ok(Done::Live));
    }
    let lines = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 7, "{lines:?}");
    assert!(lines.iter().any(|line| line.contains("version 2 taken from a")), "{lines:?}");
}

#[test]
fn a_stop_is_over_on_a_server_that_did_not_hear_it() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy, &two.b]);
    assert_eq!(two.bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    let _ = two.b_looks();
    assert_eq!(grants(&two.site_b()).len(), 1);
    two.give(&Change::Stop("GitHub".to_string()), &[&two.bed.proxy, &two.b], &[&two.bed.proxy], NOW + 1);
    // b was off. Its next look takes the stop, and does not bring the key back to a with its own.
    let _ = two.a_looks();
    assert!(list::held(&two.bed.site, NOW).unwrap().unwrap().keys.is_empty());
    let _ = two.b_looks();
    assert!(list::held(&two.site_b(), NOW).unwrap().unwrap().keys.is_empty() && grants(&two.site_b()).is_empty());
    let (path, signed) = two.bed.package(&secret, Do::Live, 3, CLOSED);
    assert!(take::take_in(&two.site_b(), &Limits::default(), NOW, &path, &signed).is_err());
}

#[test]
fn a_key_that_another_computer_signed_again_is_over_wherever_a_server_knows_of_the_stop() {
    let two = Two::new();
    let _ = two.key("GitHub", May::Live, &[&two.bed.proxy, &two.b]);
    let first = list::held_text(&two.bed.site).unwrap().unwrap();
    // The stop reaches b only. Then another computer of the owner, which does not know of it, signs the list that a has once more.
    two.give(&Change::Stop("GitHub".to_string()), &[&two.bed.proxy, &two.b], &[&two.b], NOW + 1);
    let before = list::open(&two.bed.owner.verify_keys(), &first, NOW).unwrap();
    let again = next(HOST, &before.servers, Some(&before), &Change::Servers, NOW + 2).unwrap();
    list::accept(&two.bed.proxy, &sign_list(&again, &two.bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let keys = |site: &Store| list::held(site, NOW).unwrap().unwrap().keys.len();
    assert_eq!((keys(&two.bed.site), keys(&two.site_b())), (1, 0));
    let _ = two.b_looks();
    assert_eq!(keys(&two.site_b()), 0, "the newer list does not bring it back to b");
    let lines = two.a_looks();
    assert!(keys(&two.bed.site) == 0 && lines.iter().any(|line| line.contains("GitHub stopped")), "{lines:?}");
    // Both say the same now, so nobody asks any more.
    let _ = two.asked();
    let _ = (two.a_looks(), two.b_looks());
    assert!(!two.asked().iter().any(|question| question.contains("deploys")), "nothing new");
    // An id that no list names is not remembered: nobody fills the list of what is over.
    assert!(list::stop_too(&two.bed.site, &[[7; 32]], NOW).unwrap().is_empty());
    assert_eq!(list::stopped_here(&two.bed.site).unwrap().len(), 1);
}

#[test]
fn a_server_with_a_full_disk_fetches_no_version_of_a_key_and_asks_again_later() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy]);
    assert_eq!(two.bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    let look = |limits: &Limits, now: u64| CatchUp { store: &two.b, limits, transport: &Way { two: &two, from: B, to: &two.bed.proxy } }.look(now);
    let full = crate::deploykey::room::tests::full();
    let lines = look(&full, NOW);
    assert!(lines.iter().any(|line| line.contains("version 2 of a, uploaded with a deploy key, is not fetched") && line.contains("too full")), "{lines:?}");
    assert!(live_on(&two.site_b()) == 1 && !two.asked().iter().any(|question| question.contains("build")));
    // Said once, and not with each look; the keys themselves are here.
    assert!(!look(&full, NOW + 60).iter().any(|line| line.contains("too full")));
    assert_eq!(list::held(&two.site_b(), NOW).unwrap().unwrap().keys.len(), 1);
    let lines = look(&Limits::default(), NOW + 2 * 3_600);
    assert_eq!(live_on(&two.site_b()), 2, "{lines:?}");
}

/// The way from b to a, and to a third server.
struct Ways<'a> {
    two: &'a Two,
    c: &'a Store,
}

impl Transport for Ways<'_> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let to = if call.url.contains(C) { self.c } else { &self.two.bed.proxy };
        Way { two: self.two, from: B, to }.send(call)
    }
}

#[test]
fn a_stop_that_the_second_server_knows_counts_before_the_version_of_the_first() {
    let two = Two::new();
    let c = proxy_of(&two.bed.dir, "c", &two.bed.owner);
    two.bed.owner_puts_on(&c.ensure_site(HOST).unwrap(), 1, CLOSED);
    let all = [&two.bed.proxy, &two.b, &c];
    let mut list = proxylist::held(two.b.root(), "main").unwrap().unwrap();
    list.members.push(Member { name: "c".to_string(), id: fingerprint(&c.bridge_public().unwrap()), link: crate::fixtures::link_of(&c), addresses: vec![C.parse().unwrap()], ..list.members[0].clone() });
    list.serial += 1;
    let signed = proxylist::sign(&list, &two.bed.owner, NOW, &mut OsRng).unwrap();
    for store in all {
        proxylist::accept(store, &signed, NOW).unwrap();
    }
    let (secret, add) = new_key(HOST, Wish::new("GitHub", May::Live), &mut OsRng).unwrap();
    two.give(&add, &all, &all, NOW);
    // The key was taken from its owner and stopped. a, which b asks first, did not hear of it and has a version of the thief.
    assert_eq!(two.bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    two.give(&Change::Stop("GitHub".to_string()), &all, &[&c], NOW + 1);
    let lines = CatchUp { store: &two.b, limits: &Limits::default(), transport: &Ways { two: &two, c: &c } }.look(NOW);
    assert_eq!(live_on(&two.site_b()), 1, "{lines:?}");
    assert!(list::held(&two.site_b(), NOW).unwrap().unwrap().keys.is_empty(), "{lines:?}");
    let asked = two.asked();
    assert!(asked.iter().filter(|question| question.contains("deploys")).count() == 2 && !asked.iter().any(|question| question.contains("build")), "{asked:?}");
}

#[test]
fn an_old_key_that_was_replaced_is_over_on_a_server_that_was_off_and_the_new_one_works_there() {
    let two = Two::new();
    let old = two.key("GitHub", May::Live, &[&two.bed.proxy, &two.b]);
    // b is off while the key gets another in its place.
    let (new, rotate) = crate::deploykey::owner::new_key_for(HOST, "GitHub", "ac-1f2e", &mut OsRng).unwrap();
    two.give(&rotate, &[&two.bed.proxy, &two.b], &[&two.bed.proxy], NOW + 1);
    assert!(two.bed.upload(&old, Do::Live, 2, CLOSED).is_err(), "over on the server that heard it");
    // Its first look, before its door opens: the old one is over there too.
    let lines = two.b_looks();
    let take = |secret: &Secret, version: u64| {
        let (path, signed) = two.bed.package(secret, Do::Live, version, CLOSED);
        take::take_in(&two.site_b(), &Limits::default(), NOW, &path, &signed)
    };
    assert!(take(&old, 2).is_err(), "{lines:?}");
    assert!(matches!(take(&new, 3), Ok(Done::Live)));
    // The list from before brings it back on neither.
    let held = list::held(&two.site_b(), NOW).unwrap().unwrap();
    assert_eq!((held.keys.len(), held.keys[0].by.as_str(), held.stopped.contains(&old.id().unwrap())), (1, "ac-1f2e", true));
}

#[test]
fn a_server_that_is_behind_does_not_undo_a_rollback() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy, &two.b]);
    let first = two.bed.site.current().unwrap().unwrap().file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(two.bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    let _ = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 2);
    // The owner goes back on a; b was off, or hears of it a moment later.
    two.bed.site.set_current(&first).unwrap();
    take::settle(&two.bed.site, &Limits::default(), NOW);
    two.asked();
    let lines = two.a_looks();
    assert_eq!(two.bed.live(), 1, "{lines:?}");
    assert!(!two.asked().iter().any(|question| question.contains("build")), "its package is not even asked for");
}

#[test]
fn a_version_that_the_owner_took_back_does_not_reach_a_server_that_was_off() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Ask, &[&two.bed.proxy, &two.b]);
    let old = crate::site::Live::read(&two.bed.site.current().unwrap().unwrap()).unwrap().root;
    let first = two.bed.site.current().unwrap().unwrap().file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(two.bed.upload(&secret, Do::Ask, 2, WIDER), Ok(Done::Waits));
    let waits = take::tickets(&two.bed.site)[0].clone();
    two.give(&two.bed.yes(&waits), &[&two.bed.proxy, &two.b], &[&two.bed.proxy], NOW + 1);
    assert_eq!(two.bed.live(), 2);
    // It is bad: the owner goes back on a while b is off. The yes is still on the list.
    two.bed.site.set_current(&first).unwrap();
    take::settle(&two.bed.site, &Limits::default(), NOW);
    let _ = two.b_looks();
    assert_eq!((two.bed.live(), live_on(&two.site_b())), (1, 1));
    // And b, which has the release of the network by now, does not take it from anybody who kept it.
    crate::plan::Plan::update(&two.site_b(), |plan| {
        plan.mode = crate::plan::Mode::Staged;
        plan.rollout = Some(crate::plan::Rollout { new: waits.ticket.build, old: Some(old), percent: 0, issued: NOW });
        Ok(())
    })
    .unwrap();
    let (path, _) = two.bed.package(&secret, Do::Ask, 9, WIDER);
    let bytes = std::fs::read(two.bed.site.version_dir(&waits.ticket.build).unwrap().join(catchup::SIGNED_FILE)).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let why = take::take_in(&two.site_b(), &Limits::default(), NOW, &path, &waits).unwrap_err().message;
    assert!(why.contains("deploy-behind"), "{why}");
}

#[test]
fn a_version_that_waited_on_a_server_that_was_off_and_was_taken_back_meanwhile_does_not_go_live_there() {
    use crate::released::{self, Release};
    let two = Two::new();
    let secret = two.key("GitHub", May::Ask, &[&two.bed.proxy, &two.b]);
    let old = crate::site::Live::read(&two.bed.site.current().unwrap().unwrap()).unwrap().root;
    let first = two.bed.site.current().unwrap().unwrap().file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(two.bed.upload(&secret, Do::Ask, 2, WIDER), Ok(Done::Waits));
    let waits = take::tickets(&two.bed.site)[0].clone();
    let _ = two.b_looks();
    assert_eq!(take::tickets(&two.site_b()).len(), 1, "it waits on both");
    // b is off. The owner lets it live, and goes back from it on the whole network.
    two.give(&two.bed.yes(&waits), &[&two.bed.proxy, &two.b], &[&two.bed.proxy], NOW + 1);
    let release = Release { network: "main".to_string(), host: HOST.to_string(), new: waits.ticket.build, old: Some(old), percent: 0, database: crate::released::Database::NotOnAFile, issued: NOW + 5 };
    released::accept(&two.bed.proxy, &released::sign(&release, &two.bed.owner, NOW, &mut OsRng).unwrap(), NOW, 30).unwrap();
    two.bed.site.set_current(&first).unwrap();
    take::settle(&two.bed.site, &Limits::default(), NOW);
    let lines = two.b_looks();
    assert_eq!((live_on(&two.site_b()), take::tickets(&two.site_b()).len()), (1, 0), "{lines:?}");
}

#[test]
fn one_server_does_not_use_up_the_numbers_of_the_others_and_a_late_ticket_is_not_taken() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Live, &[&two.bed.proxy, &two.b]);
    let of = |version: u64| two.bed.package(&secret, Do::Live, version, CLOSED).1;
    assert!(wants(&two.site_b(), &of(2), NOW).unwrap() && wants(&two.site_b(), &of(5_000), NOW).unwrap());
    assert!(!wants(&two.site_b(), &of(1 << 50), NOW).unwrap());
    // Dated back into the life of a key that ended: for a week and no longer.
    let end = list::held(&two.site_b(), NOW).unwrap().unwrap().keys[0].until;
    assert!(wants(&two.site_b(), &of(2), end + 86_400).unwrap() && !wants(&two.site_b(), &of(2), end + 8 * 86_400).unwrap());
}

#[test]
fn a_preview_with_the_number_of_the_owner_keeps_no_version_of_his_away() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Preview, &[&two.bed.proxy, &two.b]);
    // The owner's next version has the number that a preview has on b, which he could not ask.
    let (path, signed) = two.bed.package(&secret, Do::Preview, 2, CLOSED);
    take::take_in(&two.site_b(), &Limits::default(), NOW, &path, &signed).unwrap();
    two.bed.owner_puts(2, CLOSED);
    let lines = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 2, "{lines:?}");
    assert!(!take::is_of_key(&two.site_b().current().unwrap().unwrap()) && grants(&two.site_b()).is_empty());
}

#[test]
fn a_yes_reaches_a_server_with_the_version_that_waited() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Ask, &[&two.bed.proxy, &two.b]);
    assert_eq!(two.bed.upload(&secret, Do::Ask, 2, WIDER), Ok(Done::Waits));
    let yes = two.bed.yes(&take::tickets(&two.bed.site)[0]);
    two.give(&yes, &[&two.bed.proxy, &two.b], &[&two.bed.proxy], NOW + 1);
    assert_eq!((two.bed.live(), live_on(&two.site_b())), (2, 1));
    let lines = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 2, "{lines:?}");
}

#[test]
fn only_the_servers_of_the_list_get_anything() {
    let two = Two::new();
    let (secret, add) = new_key(HOST, Wish::new("GitHub", May::Live), &mut OsRng).unwrap();
    // The site is on b too, and the owner made the keys for a alone.
    two.give(&add, &[&two.bed.proxy], &[&two.bed.proxy], NOW);
    assert_eq!(two.bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    let own = crate::control::proxy_fingerprint(&two.b).unwrap();
    let build = take::tickets(&two.bed.site)[0].ticket.build;
    assert!(export(&two.bed.site, &own, NOW).is_none() && package(&two.bed.site, &own, &build, NOW).is_none());
    assert!(!catchup::live_text(&two.bed.proxy, &own, NOW).contains("deploys"));
    let _ = two.b_looks();
    assert_eq!(live_on(&two.site_b()), 1);
    // A build without a ticket is no build of a key: the version of the owner has its own way.
    let ours = crate::control::proxy_fingerprint(&two.bed.proxy).unwrap();
    let owners = crate::site::Live::read(&two.bed.site.version_dir(&build).unwrap().parent().unwrap().join(two.bed.site.versions()[0].clone())).unwrap().root;
    assert!(package(&two.bed.site, &ours, &owners, NOW).is_none() && package(&two.bed.site, &ours, &build, NOW).is_some());
}

#[test]
fn what_another_server_makes_up_is_refused_and_not_fetched_again_and_again() {
    let two = Two::new();
    let secret = two.key("GitHub", May::Preview, &[&two.bed.proxy, &two.b]);
    // a was taken over: it hands out a ticket that its key may not have, one with a broken signature, and a list of a stranger.
    let (_, may_not) = two.bed.package(&secret, Do::Live, 5, CLOSED);
    let (_, good) = two.bed.package(&secret, Do::Preview, 6, CLOSED);
    let broken = good.text.replace("\"version\":6", "\"version\":7");
    let text = list::held_text(&two.site_b()).unwrap().unwrap();
    let hand = |text: &str, tickets: &[&str]| json!({"v": 1, "keys": text, "over": [], "tickets": tickets}).to_string().into_bytes();
    let wanted_at = |tickets: &[&str], now: u64| -> Vec<Signed> { take(&two.b, HOST, &hand(&text, tickets), &Limits::default(), now).unwrap().1.into_iter().filter(|signed| wants(&two.site_b(), signed, now).unwrap()).collect() };
    let wanted = wanted_at(&[&may_not.text, &broken, &good.text], NOW);
    assert_eq!(wanted.iter().map(|signed| signed.ticket.version).collect::<Vec<_>>(), [6]);
    // The package that comes for it is another one: refused, and not asked for again in the next minutes.
    let (other, _) = two.bed.package(&secret, Do::Preview, 8, CLOSED);
    assert!(take_package(&two.site_b(), &std::fs::read(other).unwrap(), &wanted[0], &Limits::default(), NOW).is_err());
    assert!(wanted_at(&[&good.text], NOW + 60).is_empty());
    assert!(wanted_at(&[&good.text], NOW + 3_700).is_empty(), "its link is over by then");
    let (stranger, _) = crate::records::generate_control_key(&mut OsRng).map(|(_, secret)| (secret, ())).unwrap();
    let keys = list::Keys { serial: u64::from(u32::MAX) * 100, ..list::held(&two.site_b(), NOW).unwrap().unwrap() };
    let forged = sign_list(&keys, &stranger, NOW, &mut OsRng).unwrap();
    assert!(take(&two.b, HOST, &hand(&forged, &[]), &Limits::default(), NOW).is_err());
    assert!(take(&two.b, HOST, b"{}", &Limits::default(), NOW).is_err());
}
