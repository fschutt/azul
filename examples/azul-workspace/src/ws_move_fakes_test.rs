//! The sample world of the move: the old name servers, the registry, the account of the testbeds, the
//! clock and the saved state. Nothing here reaches a real server or a real Cloudflare account.

use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    dns::Kind,
    limits::Limits,
    move_dns::{Mover, DS_TYPE, SRV_TYPE},
    registrar,
    stalwart_plan::Secret,
};

use super::*;
use crate::ws_fakes::SAMPLE_CF_TOKEN;

fn old_addresses(world: &MoveWorld) -> Vec<SocketAddr> {
    world.name_servers(SAMPLE_DOMAIN).map(|entries| entries.into_iter().flat_map(|entry| entry.addresses).collect()).unwrap_or_default()
}

/// The zone of the shop is made at the account, as "Start" does.
fn make_zone(world: &MoveWorld) -> azworkspace_core::move_dns::MoveSession {
    let cf = Cloudflare::new(world, Secret::new(SAMPLE_CF_TOKEN), Endpoints::production(), Limits::default());
    let account = registrar::accounts(&cf).expect("the key sees the account").remove(0);
    let pace = CountingPace::at(1_000);
    Mover::new(&cf, world, &pace).start(SAMPLE_DOMAIN, &account.id).expect("the zone is made")
}

#[test]
fn the_registry_names_the_old_servers_of_the_shop_and_cloudflare_for_the_domain_that_is_there() {
    let world = MoveWorld::new();
    let hosts: Vec<String> = world.name_servers(SAMPLE_DOMAIN).expect("delegated").into_iter().map(|entry| entry.host).collect();
    assert_eq!(hosts, OLD_SERVERS.map(String::from));
    let cloudflare = world.name_servers(crate::ws_fakes::CASE_CONNECT).expect("delegated");
    assert!(cloudflare.iter().all(|entry| entry.host.ends_with(CLOUDFLARE_NS_SUFFIX)));
    assert!(world.name_servers("nowhere.example").is_err(), "a domain that is not delegated says so");
}

#[test]
fn every_name_server_has_an_address_and_the_groups_are_told_apart() {
    let world = MoveWorld::new();
    let old = old_addresses(&world);
    assert_eq!(old.len(), 2);
    assert_eq!(group_of(&old), Group::Old);
    assert_ne!(old[0], old[1], "two servers, two addresses");
    let new = world.resolve_servers(&["matteo.ns.cloudflare.com".to_string(), "ruth.ns.cloudflare.com".to_string()]);
    assert!(new.iter().all(|entry| group_of(&entry.addresses) == Group::Cloudflare));
    assert_eq!(group_of(&world.public_servers()[0].addresses), Group::Public);
    assert_eq!(address_of("ns01.domaincontrol.com"), address_of("NS01.domaincontrol.com."), "the same server by any spelling");
}

#[test]
fn the_old_servers_answer_in_the_form_the_client_reads() {
    let world = MoveWorld::new();
    let old = world.ask(&old_addresses(&world), false);
    assert_eq!(old.lookup(SAMPLE_DOMAIN, Kind::A).expect("answers"), vec!["203.0.113.80"]);
    assert_eq!(old.lookup(SAMPLE_DOMAIN, Kind::Mx).expect("answers"), vec!["10 mail.shop.example"]);
    assert_eq!(old.lookup("www.shop.example", Kind::Cname).expect("answers"), vec!["shop.example"]);
    assert!(old.lookup("nothing.shop.example", Kind::A).expect("answers").is_empty());
    let more = world.ask_more(&old_addresses(&world), false);
    assert_eq!(more.caa(SAMPLE_DOMAIN).expect("answers"), vec!["0 issue \"letsencrypt.org\""]);
    assert_eq!(more.count("_imaps._tcp.shop.example", SRV_TYPE).expect("answers"), 1);
    assert_eq!(more.count("_imap._tcp.shop.example", SRV_TYPE).expect("answers"), 0);
}

#[test]
fn dnssec_is_a_count_the_scene_sets_and_the_registry_answers_it_to_anyone() {
    let world = MoveWorld::new();
    let public = world.ask_more(&[public_address()], true);
    assert_eq!(public.count(SAMPLE_DOMAIN, DS_TYPE).expect("answers"), 0);
    world.set_ds(SAMPLE_DOMAIN, 2);
    assert_eq!(public.count(SAMPLE_DOMAIN, DS_TYPE).expect("answers"), 2);
}

#[test]
fn old_servers_that_do_not_answer_make_the_scan_fail_with_its_own_words() {
    let world = MoveWorld::new();
    let mut session = make_zone(&world);
    world.silence_old(true);
    let cf = Cloudflare::new(&world, Secret::new(SAMPLE_CF_TOKEN), Endpoints::production(), Limits::default());
    let pace = CountingPace::at(1_000);
    let why = Mover::new(&cf, &world, &pace).scan(&mut session).expect_err("nobody answers");
    assert_eq!(why.key, "azworkspace-move-scan-failed");
}

#[test]
fn a_zone_that_was_made_is_answered_by_the_public_resolver_only_after_the_registry_names_its_servers() {
    let world = MoveWorld::new();
    let session = make_zone(&world);
    assert_eq!(session.step, azworkspace_core::move_dns::Step::Copy);
    assert_eq!(session.old_name_servers, OLD_SERVERS.map(String::from));
    let public = world.ask(&[public_address()], true);
    assert_eq!(public.lookup(SAMPLE_DOMAIN, Kind::A).expect("answers"), vec!["203.0.113.80"], "the old servers answer for the public until the registry changes");
    assert!(world.switch_to_cloudflare(SAMPLE_DOMAIN));
    let after: Vec<String> = world.name_servers(SAMPLE_DOMAIN).expect("delegated").into_iter().map(|entry| entry.host).collect();
    assert_eq!(after, session.new_name_servers);
    assert_eq!(public.lookup("mail.shop.example", Kind::A).expect("answers"), vec!["203.0.113.9"], "the zone at Cloudflare answers now, with what its scan found");
    assert!(!world.switch_to_cloudflare("nowhere.example"), "a domain without a zone cannot be switched");
}

#[test]
fn the_clock_of_a_sample_run_only_counts() {
    let services = MoveServices::sample(MoveWorld::new());
    let before = services.pace.now();
    services.pace.sleep(3_600);
    assert_eq!(services.pace.now() - before, 3_600);
    assert!(services.http.is_some() && services.world.is_some());
    assert!(MoveServices::real().http.is_none() && MoveServices::real().world.is_none());
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azworkspace-move-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

#[test]
fn the_saved_state_of_a_sample_run_stays_in_memory_and_comes_back() {
    let world = MoveWorld::new();
    let session = make_zone(&world);
    let sessions = Sessions::in_memory();
    let nowhere = Path::new("/azworkspace-test-nothing-is-written-here");
    assert!(sessions.load(nowhere, SAMPLE_DOMAIN).expect("nothing saved is no error").is_none());
    sessions.save(nowhere, &session).expect("saved in memory");
    assert_eq!(sessions.load(nowhere, SAMPLE_DOMAIN).expect("readable"), Some(session));
    assert!(!nowhere.exists(), "nothing was written to a folder");
}

#[test]
fn the_saved_state_of_a_run_for_users_is_a_file_per_domain_that_holds_no_secret() {
    let world = MoveWorld::new();
    let session = make_zone(&world);
    let dir = scratch_dir("files");
    let sessions = Sessions::files();
    sessions.save(&dir, &session).expect("saved");
    let path = dir.join(format!("move-{SAMPLE_DOMAIN}.json"));
    let text = std::fs::read_to_string(&path).expect("the file is there");
    assert!(!text.contains(SAMPLE_CF_TOKEN), "the key is in no saved state");
    assert!(text.contains("matteo.ns.cloudflare.com"));
    assert_eq!(sessions.load(&dir, SAMPLE_DOMAIN).expect("readable"), Some(session));
    assert!(sessions.load(&dir, "other.example").expect("nothing saved is no error").is_none());
    assert!(!path.with_extension("json.part").exists(), "the part file was renamed");
}

#[test]
fn a_name_that_could_leave_the_folder_is_refused_and_a_file_that_is_no_state_is_unreadable() {
    let dir = scratch_dir("refused");
    let sessions = Sessions::files();
    for bad in ["../outside", "a/b", "", ".hidden", "x y"] {
        assert!(file_of(&dir, bad).is_err(), "{bad:?} must not make a file name");
        assert_eq!(sessions.load(&dir, bad).expect_err("refused").key, "azworkspace-move-session-unreadable");
    }
    std::fs::write(dir.join("move-broken.example.json"), b"not a saved state").expect("written");
    assert_eq!(sessions.load(&dir, "broken.example").expect_err("unreadable").key, "azworkspace-move-session-unreadable");
}

#[test]
fn a_saved_state_that_is_too_big_is_not_read() {
    let dir = scratch_dir("big");
    let file = std::fs::File::create(dir.join("move-big.example.json")).expect("created");
    file.set_len(SESSION_FILE_MAX + 1).expect("sparse file");
    assert_eq!(Sessions::files().load(&dir, "big.example").expect_err("too big").key, "azworkspace-move-session-unreadable");
}
