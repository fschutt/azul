use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    deploykey::{
        bed::{proxy_of, Bed, NOW},
        owner::{next, Change, Wish},
        take, Secret,
    },
    fixtures::HOST,
    records::{generate_control_key, public_text},
};

fn keys(bed: &Bed, names: &[&str]) -> Keys {
    let own = crate::serverlist::here(&bed.proxy).unwrap();
    names.iter().fold(None, |held: Option<Keys>, name| {
        let id = Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap();
        Some(next(HOST, std::slice::from_ref(&own), held.as_ref(), &Change::Add { id, wish: Wish::new(name, May::Live) }, NOW).unwrap())
    })
    .unwrap()
}

#[test]
fn a_list_is_read_back_and_only_the_owner_signs_it() {
    let bed = Bed::new();
    let made = Keys { yes: vec![Yes { build: [5; 32], asks: [6; 32] }], stopped: vec![[7; 32]], ..keys(&bed, &["GitHub", "Haus-Forgejo"]) };
    let text = sign(&made, &bed.owner, NOW, &mut OsRng).unwrap();
    assert_eq!(open(&bed.owner.verify_keys(), &text, NOW).unwrap(), made);
    let (stranger, _) = generate_control_key(&mut OsRng).unwrap();
    assert_eq!(open(&stranger, &text, NOW).unwrap_err().code, "deploy-signature");
    assert_eq!(open(&bed.owner.verify_keys(), &text.replace("\"may\":\"live\"", "\"may\":\"preview\""), NOW).unwrap_err().code, "deploy-signature");
    assert_eq!(open(&bed.owner.verify_keys(), &text, NOW - 2 * 86_400).unwrap_err().code, "deploy-future");
    assert!(open(&bed.owner.verify_keys(), made.body().as_str(), NOW).is_err(), "no signature");
}

#[test]
fn a_list_that_says_something_odd_is_refused() {
    let bed = Bed::new();
    let good = keys(&bed, &["one", "two"]);
    let of = |change: &dyn Fn(&mut Keys)| {
        let mut keys = good.clone();
        change(&mut keys);
        Keys::parse_body(&keys.body())
    };
    assert_eq!(of(&|_| {}).unwrap(), good);
    assert!(of(&|keys| keys.keys[1].name = "one".to_string()).is_err(), "a name twice");
    assert!(of(&|keys| keys.keys[1].id = keys.keys[0].id).is_err(), "an id twice");
    assert!(of(&|keys| keys.keys[0].name = "a\u{202e}b".to_string()).is_err(), "a name that turns text");
    assert!(of(&|keys| keys.keys[0].until = keys.keys[0].made + (MOST_DAYS + 1) * 86_400).is_err(), "a key for ever");
    assert!(of(&|keys| keys.keys[0].previews = MOST_PREVIEWS + 1).is_err());
    assert!(of(&|keys| keys.servers.clear()).is_err());
    assert!(of(&|keys| keys.site = "a/b".to_string()).is_err());
    assert!(of(&|keys| keys.yes = vec![Yes { build: [1; 32], asks: [1; 32] }; MAX_YES + 1]).is_err());
    assert!(of(&|keys| keys.stopped = vec![[1; 32]; MAX_STOPPED + 1]).is_err());
    assert!(Keys::parse_body(&good.body().replace("{\"v\":1", "{\"v\":2")).is_err());
    assert!(Keys::parse_body(&good.body().replace("\"stopped\":[]", "\"stopped\":[],\"more\":1")).is_err(), "a member that this program does not know");
}

#[test]
fn a_key_is_found_by_its_name_or_the_start_of_its_id() {
    let bed = Bed::new();
    let keys = keys(&bed, &["GitHub", "Forgejo"]);
    let id = hex(&keys.keys[1].id);
    assert_eq!(keys.find("GitHub").unwrap().name, "GitHub");
    assert_eq!(keys.find(&id[..12]).unwrap().name, "Forgejo");
    assert!(keys.find(&id[..4]).is_err() && keys.find("nobody").is_err() && keys.find("").is_err());
}

#[test]
fn a_server_keeps_the_newest_list_that_is_for_it() {
    let bed = Bed::new();
    let first = keys(&bed, &["GitHub"]);
    let taken = accept(&bed.proxy, &sign(&first, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert!(taken.new);
    // The same list with another signature is the same list.
    assert!(!accept(&bed.proxy, &sign(&first, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap().new);
    let second = next(HOST, &first.servers, Some(&first), &Change::Stop("GitHub".to_string()), NOW + 5).unwrap();
    accept(&bed.proxy, &sign(&second, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(accept(&bed.proxy, &sign(&first, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap_err().code, "deploy-older");
    assert!(held(&bed.site, NOW).unwrap().unwrap().keys.is_empty(), "the key that was stopped does not come back");
    let elsewhere = Keys { servers: vec![ForServer::alone("0".repeat(32))], serial: u64::from(u32::MAX), ..first.clone() };
    assert_eq!(accept(&bed.proxy, &sign(&elsewhere, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap_err().code, "deploy-not-here");
    let other = Keys { site: "other.example.org".to_string(), ..first };
    assert_eq!(accept(&bed.proxy, &sign(&other, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap_err().code, "deploy-no-site");
    assert!(!bed.proxy.site_names().contains(&"other.example.org".to_string()), "a list makes no site");
}

#[test]
fn a_key_that_was_stopped_here_is_over_whatever_a_later_list_says() {
    let bed = Bed::new();
    let first = keys(&bed, &["GitHub", "Forgejo"]);
    let take = |keys: &Keys| accept(&bed.proxy, &sign(keys, &bed.owner, NOW, &mut OsRng).unwrap(), NOW);
    take(&first).unwrap();
    take(&next(HOST, &first.servers, Some(&first), &Change::Stop("GitHub".to_string()), NOW + 5).unwrap()).unwrap();
    // The owner works from a computer that knows the old list only, and signs it on with a higher number.
    let again = next(HOST, &first.servers, Some(&first), &Change::Servers, NOW + 60).unwrap();
    assert!(again.keys.iter().any(|key| key.name == "GitHub") && again.stopped.is_empty());
    assert!(take(&again).unwrap().new);
    assert_eq!(held(&bed.site, NOW).unwrap().unwrap().keys.iter().map(|key| key.name.as_str()).collect::<Vec<_>>(), ["Forgejo"]);
    // A server that never had the key hears of the stop from the list itself.
    let stopped = next(HOST, &first.servers, Some(&first), &Change::Stop("Forgejo".to_string()), NOW + 90).unwrap();
    assert_eq!(stopped.stopped, [first.keys[1].id]);
    take(&stopped).unwrap();
    assert_eq!(stopped_here(&bed.site).unwrap(), [first.keys[0].id, first.keys[1].id]);
    // What was stopped cannot be read any more: then no key works.
    perm::write_file(&dir(&bed.site).join("stopped.txt"), b"x", 0o600, true).unwrap();
    assert_eq!(held(&bed.site, NOW).unwrap_err().code, "deploy-stopped");
}

#[test]
fn a_list_from_before_the_site_was_taken_away_is_refused() {
    let bed = Bed::new();
    let old = sign(&keys(&bed, &["GitHub"]), &bed.owner, NOW, &mut OsRng).unwrap();
    crate::released::forget(&bed.proxy, HOST, NOW + 10).unwrap();
    assert_eq!(accept(&bed.proxy, &old, NOW + 20).unwrap_err().code, "deploy-gone");
    let own = crate::serverlist::here(&bed.proxy).unwrap();
    let new = next(HOST, &[own], None, &Change::Servers, NOW + 30).unwrap();
    assert!(accept(&bed.proxy, &sign(&new, &bed.owner, NOW, &mut OsRng).unwrap(), NOW + 30).unwrap().new);
}

#[test]
fn a_list_of_the_owner_of_before_opens_nothing() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let (_, new) = generate_control_key(&mut OsRng).unwrap();
    control::trust(&bed.proxy, &public_text(&new.verify_keys()), true).unwrap();
    assert_eq!(held(&bed.site, NOW).unwrap_err().code, "deploy-signature");
    assert!(bed.upload(&secret, Do::Live, 2, crate::deploykey::bed::CLOSED).is_err());
    assert_eq!(bed.live(), 1);
    // The next list of the owner of now takes its place, whatever its number is.
    let own = crate::serverlist::here(&bed.proxy).unwrap();
    let list = next(HOST, &[own], None, &Change::Servers, NOW).unwrap();
    assert!(accept(&bed.proxy, &sign(&list, &new, NOW, &mut OsRng).unwrap(), NOW).unwrap().new);
    assert!(take::settle(&bed.site, &crate::deploykey::bed::roomy(), NOW).is_empty());
}

#[test]
fn a_site_that_follows_a_link_takes_no_keys() {
    let bed = Bed::new();
    std::fs::write(bed.site.place_file(), "x").unwrap();
    let text = sign(&keys(&bed, &["GitHub"]), &bed.owner, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&bed.proxy, &text, NOW).unwrap_err().code, "deploy-follows");
}

#[test]
fn another_proxy_does_not_take_the_list() {
    let bed = Bed::new();
    let other = proxy_of(&bed.dir, "b", &bed.owner);
    bed.owner_puts_on(&other.ensure_site(HOST).unwrap(), 1, "");
    let text = sign(&keys(&bed, &["GitHub"]), &bed.owner, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&other, &text, NOW).unwrap_err().code, "deploy-not-here");
}
