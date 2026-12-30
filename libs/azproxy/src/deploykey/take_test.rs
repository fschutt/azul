use std::sync::Arc;

use super::*;
use crate::{
    deploykey::{
        bed::{roomy, Bed, CLOSED, NOW, WIDER},
        list::{accept, sign, May, Yes},
        owner::{next, Change, Wish},
        ticket::Link,
        Secret,
    },
    fixtures::{authored, container_with, keyset, open, Keyset, HOST, SITE},
    plan::{token_hash, Mode, Rollout},
    status::load_publisher,
};

fn refused(done: Result<Done, String>, word: &str) {
    let why = done.unwrap_err();
    assert!(why.contains(word), "{why}");
}

fn root_of(site: &Store, version: u64) -> [u8; 32] {
    let name = site.versions().into_iter().find(|name| name.split_once('-').unwrap().0.parse() == Ok(version)).unwrap();
    Live::read(&site.versions_dir().join(name)).unwrap().root
}

fn rolls(site: &Store, new: u64, old: u64, percent: u8) {
    let rollout = Rollout { new: root_of(site, new), old: Some(root_of(site, old)), percent, issued: NOW };
    Plan::update(site, |plan| {
        plan.mode = Mode::Staged;
        plan.rollout = Some(rollout);
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_version_of_a_key_is_live_and_the_site_stays_the_one_of_the_owner() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    assert_eq!(bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    assert_eq!(bed.live(), 2);
    assert_eq!(load_publisher(&bed.site).unwrap(), Some(bed.publisher.owner.publisher()), "the pin does not move to the key");
    bed.owner_puts(3, CLOSED);
    assert_eq!(bed.live(), 3);
    refused(bed.upload(&secret, Do::Live, 2, CLOSED), "older version is refused");
    assert_eq!(bed.upload(&secret, Do::Live, 4, CLOSED), Ok(Done::Live));
}

#[test]
fn a_key_opens_nothing_new_however_many_steps_it_takes() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    refused(bed.upload(&secret, Do::Live, 2, WIDER), "asks for something new");
    refused(bed.upload(&secret, Do::Preview, 2, WIDER), "asks for something new");
    assert_eq!((bed.live(), grants(&bed.site).len()), (1, 0));
    // What the owner let is the measure, also when the key took it away meanwhile.
    bed.owner_puts(2, WIDER);
    assert_eq!(bed.upload(&secret, Do::Live, 3, CLOSED), Ok(Done::Live));
    assert_eq!(bed.upload(&secret, Do::Live, 4, WIDER), Ok(Done::Live));
    // And the next version of the owner is the next measure.
    bed.owner_puts(5, CLOSED);
    refused(bed.upload(&secret, Do::Live, 6, WIDER), "asks for something new");
}

#[test]
fn a_site_without_a_version_of_the_owner_takes_none_of_a_key() {
    let bed = Bed::empty();
    let secret = bed.key("GitHub", May::Live);
    refused(bed.upload(&secret, Do::Live, 1, CLOSED), "deploy-nothing-let");
    refused(bed.upload(&secret, Do::Preview, 1, CLOSED), "deploy-nothing-let");
    assert_eq!(load_publisher(&bed.site).unwrap(), None, "a key is never the first word on whose site it is");
    assert!(tickets(&bed.site).is_empty());
}

#[test]
fn a_version_of_the_owner_whose_package_is_gone_is_no_measure() {
    let bed = Bed::new();
    fs::remove_file(bed.site.current().unwrap().unwrap().join(SIGNED_FILE)).unwrap();
    let secret = bed.key("GitHub", May::Live);
    refused(bed.upload(&secret, Do::Live, 2, CLOSED), "deploy-nothing-let");
}

#[test]
fn a_key_does_what_it_may_and_nothing_after_its_end_or_its_stop() {
    let bed = Bed::new();
    let (preview, ask) = (bed.key("previews", May::Preview), bed.key("asks", May::Ask));
    refused(bed.upload(&preview, Do::Live, 2, CLOSED), "deploy-may-not");
    refused(bed.upload(&preview, Do::Ask, 2, CLOSED), "deploy-may-not");
    refused(bed.upload(&ask, Do::Live, 2, CLOSED), "deploy-may-not");
    let short = bed.key_with(Wish { days: 1, ..Wish::new("short", May::Live) });
    let (path, late) = bed.package_at(&short, Do::Live, 2, &authored(CLOSED), NOW + 86_400);
    let why = take_in(&bed.site, &roomy(), NOW + 86_400, &path, &late).unwrap_err();
    assert!(why.message.contains("deploy-ended"), "{}", why.message);
    let stopped = bed.key("stopped", May::Live);
    bed.change(&Change::Stop("stopped".to_string()), NOW).unwrap();
    refused(bed.upload(&stopped, Do::Live, 2, CLOSED), "deploy-stopped");
    refused(bed.upload(&Secret::generate(HOST, &mut azul_crypto::rng::OsRng).unwrap(), Do::Live, 2, CLOSED), "deploy-stopped");
    assert_eq!(bed.live(), 1);
}

#[test]
fn the_package_is_the_one_that_the_ticket_names_and_of_this_site() {
    let bed = Bed::new();
    let (one, two) = (bed.key("one", May::Live), bed.key("two", May::Live));
    let (first, _) = bed.package(&one, Do::Live, 2, CLOSED);
    let (_, other) = bed.package(&one, Do::Live, 3, CLOSED);
    let take = |path: &Path, signed: &Signed| take_in(&bed.site, &roomy(), NOW, path, signed).unwrap_err().message;
    assert!(take(&first, &other).contains("deploy-other-file"));
    let (_, of_two) = bed.package(&two, Do::Live, 2, CLOSED);
    assert!(take(&first, &of_two).contains("sdt-"), "a package of another key");
    // Another site under this name: the id of the site differs.
    let keys = Keyset { owner: one.keys().unwrap(), bridge: keyset().bridge };
    let (bytes, written) = container_with(&keys, &authored(CLOSED), [9; 16], 2, &[("index.html", b"x")]);
    let path = bed.dir.path().join("other.sdt");
    fs::write(&path, &bytes).unwrap();
    let (_, mut signed) = bed.package(&one, Do::Live, 2, CLOSED);
    signed.ticket.build = written.root;
    assert!(take(&path, &signed).contains("another site"));
    assert_eq!((bed.live(), tickets(&bed.site).len()), (1, 0));
}

#[test]
fn a_preview_is_for_its_link_and_closes_with_its_key() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Preview);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    assert_eq!(bed.live(), 1);
    let open = grants(&bed.site);
    assert_eq!((open.len(), open[0].token, open[0].until), (1, token_hash(HOST, "secret"), NOW + 3_600));
    assert!(!Plan::load(&bed.site).unwrap().names(&open[0].root), "it is no word of the owner");
    let version = bed.site.version_dir(&open[0].root).unwrap();
    assert!(is_of_key(&version) && is_beside(&version));
    // The picture that the listener answers from has it, beside the live version.
    let shared = crate::server::Shared::new(None);
    shared.set_arc(Arc::new(crate::site::Site::load(&bed.site.current().unwrap().unwrap()).unwrap()));
    assert_eq!(crate::rollout::take(&bed.site, &roomy(), &shared), None);
    assert!(crate::rollout::holds_preview(&shared, Some("azp-preview=secret"), NOW) && !crate::rollout::holds_preview(&shared, Some("azp-preview=other"), NOW));
    bed.change(&Change::Stop("GitHub".to_string()), NOW).unwrap();
    assert!(grants(&bed.site).is_empty() && tickets(&bed.site).is_empty());
    assert_eq!(crate::rollout::take(&bed.site, &roomy(), &shared), None);
    assert!(!crate::rollout::holds_preview(&shared, Some("azp-preview=secret"), NOW));
}

#[test]
fn a_new_preview_closes_the_oldest_and_an_old_one_ends() {
    let bed = Bed::new();
    let secret = bed.key_with(Wish { previews: 2, ..Wish::new("GitHub", May::Preview) });
    for (version, at) in [(2, NOW), (3, NOW + 1), (4, NOW + 2)] {
        let (path, signed) = bed.package_at(&secret, Do::Preview, version, &authored(CLOSED), at);
        assert_eq!(take_in(&bed.site, &roomy(), at, &path, &signed).unwrap(), Done::Preview);
    }
    let numbers = |site: &Store| grants(site).iter().map(|grant| site.version_number(&grant.root).unwrap()).collect::<Vec<_>>();
    assert_eq!(numbers(&bed.site), [4, 3]);
    settle(&bed.site, &roomy(), NOW + 3_601);
    assert_eq!(numbers(&bed.site), [4]);
    settle(&bed.site, &roomy(), NOW + 3_602);
    assert!(grants(&bed.site).is_empty() && !previews_file(&bed.site).exists());
}

#[test]
fn the_build_of_a_preview_may_go_live_as_it_is() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    assert!(is_beside(&bed.site.version_dir(&root_of(&bed.site, 2)).unwrap()));
    assert_eq!(bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    assert_eq!((bed.live(), grants(&bed.site).len()), (2, 1));
    assert!(!is_beside(&bed.site.current().unwrap().unwrap()));
}

#[test]
fn a_rollback_never_leads_to_a_preview() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    assert_eq!(bed.upload(&secret, Do::Live, 3, CLOSED), Ok(Done::Live));
    let rows = crate::sitelist::collect(&bed.proxy, NOW, None).unwrap();
    let back = rows[0].way_back().unwrap();
    assert_eq!((back.from_number, back.to_number), (Some(3), Some(1)));
    assert!(rows[0].default_new().is_err(), "nothing waits for a share");
}

#[test]
fn a_version_waits_for_the_person_and_then_it_is_what_the_owner_let() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Ask);
    assert_eq!(bed.upload(&secret, Do::Ask, 2, WIDER), Ok(Done::Waits));
    assert_eq!((bed.live(), grants(&bed.site).len()), (1, 0));
    let waits = tickets(&bed.site);
    assert!(asks_of(&bed.site, &waits[0]).unwrap().to_text().contains("api.example.net"));
    bed.change(&bed.yes(&waits[0]), NOW + 1).unwrap();
    assert_eq!(bed.live(), 2);
    assert!(!is_beside(&bed.site.current().unwrap().unwrap()));
    // The next one with the same wishes asks for nothing new.
    assert_eq!(bed.upload(&secret, Do::Ask, 3, WIDER), Ok(Done::Waits));
    let three = tickets(&bed.site)[0].clone();
    let yes = bed.yes(&three);
    let live = bed.key("Forgejo", May::Live);
    assert_eq!(bed.upload(&live, Do::Live, 4, WIDER), Ok(Done::Live));
    // What waited and is behind now is gone.
    assert!(tickets(&bed.site).iter().all(|signed| signed.ticket.version != 3));
    bed.change(&yes, NOW + 2).unwrap();
    assert_eq!(bed.live(), 4, "a yes is no way back");
}

#[test]
fn a_version_that_the_owner_went_back_from_stays_away() {
    let bed = Bed::new();
    let (live, ask) = (bed.key("live", May::Live), bed.key("ask", May::Ask));
    let first = bed.site.current().unwrap().unwrap().file_name().unwrap().to_str().unwrap().to_string();
    let (path, two) = bed.package(&live, Do::Live, 2, CLOSED);
    assert_eq!(take_in(&bed.site, &roomy(), NOW, &path, &two).unwrap(), Done::Live);
    assert_eq!(bed.upload(&ask, Do::Ask, 3, WIDER), Ok(Done::Waits));
    let waits = tickets(&bed.site).into_iter().find(|signed| signed.ticket.what == Do::Ask).unwrap();
    bed.change(&bed.yes(&waits), NOW).unwrap();
    assert_eq!(bed.live(), 3);
    // Back to the first one. Neither the yes of before nor the ticket that somebody kept undoes that.
    bed.site.set_current(&first).unwrap();
    assert!(settle(&bed.site, &roomy(), NOW).is_empty());
    let again = take_in(&bed.site, &roomy(), NOW, &path, &two).unwrap_err().message;
    assert!(again.contains("deploy-behind"), "{again}");
    assert_eq!((bed.live(), tickets(&bed.site).len()), (1, 0), "nothing of it is handed to another server");
    assert_eq!(next_version(&bed.site).unwrap(), 4);
    assert_eq!(bed.upload(&live, Do::Live, 4, CLOSED), Ok(Done::Live), "the next number goes on");
}

/// A site without a single deploy key has such files too: a server of the network was cut off while it gave a version of the owner.
#[test]
fn an_unfinished_file_of_another_server_goes_after_a_day_also_where_there_is_no_deploy_key() {
    let bed = Bed::new();
    assert!(!crate::deploykey::list::dir(&bed.site).is_dir());
    let folder = bed.site.incoming_dir();
    let begun = |name: &str, hours: u64| {
        let file = fs::File::create(folder.join(name)).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3_600)).unwrap();
    };
    for (name, hours) in [("shared-0a.sdt.0b.part", 25), ("shared-0c.sdt.0b.part", 1), ("another.sdt", 25)] {
        begun(name, hours);
    }
    assert!(settle(&bed.site, &roomy(), NOW).is_empty());
    let left = |name: &str| folder.join(name).exists();
    assert_eq!((left("shared-0a.sdt.0b.part"), left("shared-0c.sdt.0b.part"), left("another.sdt")), (false, true, true));
}

#[test]
fn a_key_with_no_previews_makes_none() {
    let bed = Bed::new();
    let secret = bed.key_with(Wish { previews: 0, ..Wish::new("GitHub", May::Live) });
    refused(bed.upload(&secret, Do::Preview, 2, CLOSED), "no previews");
}

#[test]
fn a_yes_without_the_key_or_for_another_build_does_nothing() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Ask);
    assert_eq!(bed.upload(&secret, Do::Ask, 2, WIDER), Ok(Done::Waits));
    let waits = tickets(&bed.site)[0].clone();
    let yes = bed.yes(&waits);
    bed.change(&Change::Yes(Yes { build: [7; 32], asks: [7; 32] }), NOW).unwrap();
    // The owner was shown something else than what the build asks for.
    bed.change(&Change::Yes(Yes { build: waits.ticket.build, asks: [7; 32] }), NOW).unwrap();
    assert_eq!(bed.live(), 1);
    assert!(settle(&bed.site, &roomy(), NOW)[0].contains("something else"));
    bed.change(&Change::Stop("GitHub".to_string()), NOW).unwrap();
    bed.change(&yes, NOW).unwrap();
    assert_eq!(bed.live(), 1);
}

#[test]
fn a_site_whose_versions_wait_for_a_share_goes_live_with_a_key_that_may() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    Plan::update(&bed.site, |plan| {
        plan.mode = Mode::Staged;
        Ok(())
    })
    .unwrap();
    bed.owner_puts(2, WIDER);
    assert_eq!(bed.live(), 1, "the version of the owner waits for his share");
    refused(bed.upload(&secret, Do::Live, 3, WIDER), "asks for something new");
    // Everybody gets version 2 by the word of the owner: that is what he let, before the loop of the site has made it the live one.
    rolls(&bed.site, 2, 1, 100);
    assert_eq!(bed.upload(&secret, Do::Live, 3, WIDER), Ok(Done::Live));
    assert_eq!(bed.live(), 3);
    let plan = Plan::load(&bed.site).unwrap();
    assert_eq!((plan.mode, plan.rollout), (Mode::Staged, None), "the finished rollout does not bring version 2 back");
}

#[test]
fn a_share_of_the_owner_is_not_disturbed() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    Plan::update(&bed.site, |plan| {
        plan.mode = Mode::Staged;
        Ok(())
    })
    .unwrap();
    bed.owner_puts(2, CLOSED);
    rolls(&bed.site, 2, 1, 25);
    refused(bed.upload(&secret, Do::Live, 3, CLOSED), "deploy-share-on");
    assert_eq!(bed.upload(&secret, Do::Preview, 3, CLOSED), Ok(Done::Preview), "a preview is beside it");
    assert_eq!(Plan::load(&bed.site).unwrap().rollout.unwrap().percent, 25);
}

#[test]
fn a_ticket_for_one_build_lets_no_other_one_pass() {
    // The hole that the review of 22 December found: a preview ticket for a build that waits, sent with the package of the live version.
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let (two, _) = bed.package(&secret, Do::Live, 2, CLOSED);
    let live = fs::read(&two).unwrap();
    assert_eq!(bed.upload(&secret, Do::Live, 2, CLOSED), Ok(Done::Live));
    let live_file = bed.site.current().unwrap().unwrap().join(SIGNED_FILE);
    assert_eq!(bed.upload(&secret, Do::Ask, 3, WIDER), Ok(Done::Waits));
    let waits = tickets(&bed.site).into_iter().find(|signed| signed.ticket.what == Do::Ask).unwrap();
    let mut ticket = waits.ticket.clone();
    (ticket.what, ticket.link, ticket.nonce) = (Do::Preview, Some(Link { token: token_hash(HOST, "mine"), until: NOW + 3_600 }), [9; 16]);
    let forged = ticket::read(&ticket::sign(&ticket, &secret, &mut azul_crypto::rng::OsRng).unwrap()).unwrap();
    let why = take_in(&bed.site, &roomy(), NOW, &live_file, &forged).unwrap_err().message;
    assert!(why.contains("deploy-other-file"), "{why}");
    settle(&bed.site, &roomy(), NOW);
    assert!(grants(&bed.site).is_empty());
    // Also when somebody puts the ticket itself there: the folder of the version says what it was taken for.
    write_ticket(&bed.site, &forged).unwrap();
    settle(&bed.site, &roomy(), NOW);
    assert!(grants(&bed.site).is_empty());
    // The same with a yes of before and a higher number.
    bed.change(&bed.yes(&waits), NOW).unwrap();
    assert_eq!(bed.live(), 3);
    let first = bed.site.versions()[0].clone();
    bed.site.set_current(&first).unwrap();
    let mut higher = waits.ticket.clone();
    (higher.version, higher.nonce) = (50, [8; 16]);
    let higher = ticket::read(&ticket::sign(&higher, &secret, &mut azul_crypto::rng::OsRng).unwrap()).unwrap();
    assert!(take_in(&bed.site, &roomy(), NOW, &live_file, &higher).is_err());
    write_ticket(&bed.site, &higher).unwrap();
    settle(&bed.site, &roomy(), NOW);
    assert_eq!(bed.live(), 1);
    let _ = live;
}

#[test]
fn a_number_is_one_version() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    refused(bed.upload(&secret, Do::Preview, 2, WIDER), "deploy-number-taken");
    refused(bed.upload(&secret, Do::Ask, 2, WIDER), "deploy-number-taken");
    // The owner is told a number above it, and one of his that has it all the same takes its place.
    let rows = crate::sitelist::collect(&bed.proxy, NOW, None).unwrap();
    assert_eq!((rows[0].highest, rows[0].staged.len()), (2, 0));
    bed.owner_puts(2, CLOSED);
    assert_eq!((bed.live(), grants(&bed.site).len(), tickets(&bed.site).len(), bed.site.versions().len()), (2, 0, 0, 2));
    assert!(!is_of_key(&bed.site.current().unwrap().unwrap()));
}

#[test]
fn the_way_back_passes_by_what_a_stopped_key_brought() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    for version in 2..5 {
        assert_eq!(bed.upload(&secret, Do::Live, version, CLOSED), Ok(Done::Live));
    }
    let back = || crate::sitelist::collect(&bed.proxy, NOW, None).unwrap()[0].way_back().unwrap();
    assert_eq!((back().from_number, back().to_number), (Some(4), Some(3)));
    bed.change(&Change::Stop("GitHub".to_string()), NOW).unwrap();
    assert_eq!((back().from_number, back().to_number), (Some(4), Some(1)), "to the last one of the owner");
}

#[test]
fn a_preview_beside_a_sign_in_or_an_app_takes_a_key_that_may_go_live() {
    use crate::visitor::{access, owner as visitors};
    let bed = Bed::new();
    let (preview, live) = (bed.key("previews", May::Preview), bed.key("live", May::Live));
    assert_eq!(bed.upload(&preview, Do::Preview, 2, CLOSED), Ok(Done::Preview), "a site for everybody, without a program");
    let own = crate::control::proxy_fingerprint(&bed.proxy).unwrap();
    let change = visitors::Change::Settings(serde_json::json!({"mode": "passkeys"}));
    let settings = visitors::next(HOST, &[own], None, &change, NOW, &mut azul_crypto::rng::OsRng).unwrap();
    let text = access::sign(&settings, &bed.owner, NOW, &mut azul_crypto::rng::OsRng).unwrap();
    access::accept(&bed.proxy, &text, access::From::Peer, NOW).unwrap();
    // The preview from before the sign-in is closed with the next look, as a new one is refused.
    settle(&bed.site, &roomy(), NOW);
    assert!(grants(&bed.site).is_empty());
    refused(bed.upload(&preview, Do::Preview, 3, CLOSED), "deploy-app-preview");
    assert_eq!(bed.upload(&live, Do::Preview, 3, CLOSED), Ok(Done::Preview));
    settle(&bed.site, &roomy(), NOW);
    assert_eq!(grants(&bed.site).len(), 1);
}

#[test]
fn a_preview_beside_pages_that_stay_in_the_browser_takes_a_key_that_may_go_live() {
    use crate::webclient::desk::tests::{app_files, load, php_site, APP, PHP};
    let bed = Bed::new();
    let (preview, live) = (bed.key("previews", May::Preview), bed.key("live", May::Live));
    assert!(!stays_in_browsers(&bed.site, &azlin_sdt::Limits::default()));
    assert_eq!(bed.upload(&preview, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    let authored = azlin_sdt::sitefile::parse(APP, crate::fixtures::PROGRAM).unwrap().signed;
    let files = app_files("a");
    let files: Vec<(&str, &[u8])> = files.iter().map(|(path, bytes)| (*path, bytes.as_slice())).collect();
    bed.owner_puts_files(&bed.site, 3, &authored, &files);
    assert!(stays_in_browsers(&bed.site, &azlin_sdt::Limits::default()));
    settle(&bed.site, &roomy(), NOW);
    assert!(grants(&bed.site).is_empty(), "the one from before is closed");
    refused(bed.upload(&preview, Do::Preview, 4, CLOSED), "deploy-app-preview");
    assert_eq!(bed.upload(&live, Do::Preview, 4, CLOSED), Ok(Done::Preview));
    // PHP that runs in the browser: such a site needs a runner, which the bed does not have.
    let php = load(bed.dir.path(), PHP, 9, &php_site(true));
    assert!(keeps_in_browsers(php.meta.as_ref().unwrap()));
}

#[test]
fn a_preview_of_a_key_registers_no_service_worker() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Preview);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    let shared = crate::server::Shared::new(Some(crate::site::Site::load(&bed.site.current().unwrap().unwrap()).unwrap()));
    assert_eq!(crate::rollout::take(&bed.site, &roomy(), &shared), None);
    let head = format!("GET / HTTP/1.1\r\nHost: {HOST}\r\nCookie: azp-preview=secret\r\nService-Worker: script");
    let extras = crate::http::extras(head.as_bytes());
    assert!(extras.service_worker && crate::rollout::holds_preview_of_key(&shared, extras.cookie.as_deref(), NOW));
    assert!(!crate::rollout::holds_preview_of_key(&shared, Some("azp-preview=other"), NOW) && !crate::rollout::holds_preview_of_key(&shared, extras.cookie.as_deref(), NOW + 3_601));
}

/// The app of the version keeps its database in a file, and the site lived without one: the yes of the owner does not start it on an empty file.
#[test]
fn a_version_that_the_owner_lets_waits_for_the_address_of_its_database() {
    let bed = Bed::new();
    fs::write(bed.proxy.root().join("azrun.sock"), b"").unwrap();
    let run = "\n[run]\nruntime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\ncommand = [\"php\", \"-S\", \"127.0.0.1:${PORT}\"]\n[[run.mount]]\nguest = \"/data/db\"\npersist = \"db\"\nquota_mb = 16\nexclusive = true\n";
    let secret = bed.key("GitHub", May::Ask);
    let (path, signed) = bed.package_at(&secret, Do::Ask, 2, &authored(run).replace("kind = \"static\"", "kind = \"wasix\""), NOW);
    assert_eq!(take_in(&bed.site, &roomy(), NOW, &path, &signed).map_err(|failure| failure.message), Ok(Done::Waits));
    bed.change(&bed.yes(&signed), NOW + 1).unwrap();
    let lines = settle(&bed.site, &roomy(), NOW + 1);
    assert!(bed.live() == 1 && lines.iter().any(|line| line.contains("no database address")), "{lines:?}");
    crate::relay::store::save_config(&bed.site.relay_dir(), &crate::fixtures::database_of_an_app()).unwrap();
    settle(&bed.site, &roomy(), NOW + 2);
    assert_eq!(bed.live(), 2);
}

#[test]
fn a_preview_starts_no_program_for_a_key_that_may_not_go_live() {
    let bed = Bed::new();
    let run = "\n[run]\nruntime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\ncommand = [\"php\", \"-S\", \"127.0.0.1:${PORT}\"]\n";
    let text = authored(run).replace("kind = \"static\"", "kind = \"wasix\"");
    for (may, what, word) in [(May::Preview, Do::Preview, "deploy-app-preview"), (May::Ask, Do::Preview, "deploy-app-preview"), (May::Live, Do::Preview, "asks for something new")] {
        let secret = bed.key(may.word(), may);
        let (path, signed) = bed.package_at(&secret, what, 2, &text, NOW);
        let keys = Keyset { owner: secret.keys().unwrap(), bridge: keyset().bridge };
        let opened = open(fs::read(path).unwrap(), &keys);
        let said = admits(&bed.site, &opened.file, &opened.bytes, &signed, &SdtLimits::default(), NOW).unwrap().unwrap_err();
        assert!(said.contains(word), "{said}");
    }
}

#[test]
fn the_day_of_a_key_is_counted_and_a_ticket_is_used_once() {
    let bed = Bed::new();
    bed.key_with(Wish { mb_day: 2, ..Wish::new("GitHub", May::Live) });
    let key = list::held(&bed.site, NOW).unwrap().unwrap().keys[0].clone();
    let used = |at: u64, nonce: u8, bytes: u64| Use { at, key: key.id, nonce: [nonce; 16], what: Do::Live, bytes, version: 2, commit: "1f2e".to_string(), from: Some("203.0.113.9".parse().unwrap()) };
    let mib = 1024 * 1024;
    book(&bed.site, &key, used(NOW, 1, mib)).unwrap();
    assert_eq!(book(&bed.site, &key, used(NOW, 1, 1)).unwrap_err().code, "deploy-again");
    assert_eq!(book(&bed.site, &key, used(NOW, 2, mib + 1)).unwrap_err().code, "deploy-day");
    book(&bed.site, &key, used(NOW, 2, mib)).unwrap();
    book(&bed.site, &key, used(NOW + DAY, 3, 2 * mib)).unwrap();
    assert_eq!(uses(&bed.site), [used(NOW + DAY, 3, 2 * mib)], "a day later the first ones are gone");
    for nonce in 4..=(MOST_USES as u8) {
        book(&bed.site, &key, used(NOW + DAY, nonce, 0)).unwrap();
    }
    for nonce in [1, 2] {
        book(&bed.site, &key, used(NOW + DAY, nonce, 0)).unwrap();
    }
    assert_eq!(book(&bed.site, &key, used(NOW + DAY, 250, 0)).unwrap_err().code, "deploy-day", "so many uploads in a day and no more");
}

#[test]
fn what_the_keys_need_is_not_cleaned_away() {
    let bed = Bed::new();
    let (live, ask) = (bed.key("live", May::Live), bed.key("ask", May::Ask));
    assert_eq!(bed.upload(&ask, Do::Ask, 90, CLOSED), Ok(Done::Waits));
    assert_eq!(bed.upload(&live, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    for version in 3..9 {
        assert_eq!(bed.upload(&live, Do::Live, version, CLOSED), Ok(Done::Live));
    }
    let kept: Vec<u64> = bed.site.versions().iter().filter_map(|name| name.split_once('-')?.0.parse().ok()).collect();
    for needed in [1, 2, 8, 90] {
        assert!(kept.contains(&needed), "{needed} in {kept:?}: the last version of the owner, the preview, the live one, the one that waits");
    }
    assert!(kept.len() <= 7, "{kept:?}");
    assert_eq!(of_owner(&bed.site).unwrap().0, 1);
}

#[test]
fn a_ticket_whose_package_never_came_goes_after_an_hour() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let (_, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    write_ticket(&bed.site, &signed).unwrap();
    settle(&bed.site, &roomy(), NOW + 60);
    assert_eq!(tickets(&bed.site).len(), 1);
    settle(&bed.site, &roomy(), NOW + GRACE_SECONDS + 1);
    assert!(tickets(&bed.site).is_empty());
}

#[test]
fn a_list_that_is_damaged_closes_the_previews_and_the_door() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    assert_eq!(bed.upload(&secret, Do::Preview, 2, CLOSED), Ok(Done::Preview));
    let good = fs::read_to_string(list::file(&bed.site)).unwrap();
    perm::write_file(&list::file(&bed.site), good.replace("GitHub", "GitLab").as_bytes(), 0o600, true).unwrap();
    assert_eq!(settle(&bed.site, &roomy(), NOW).len(), 1);
    assert!(grants(&bed.site).is_empty());
    assert!(bed.upload(&secret, Do::Live, 3, CLOSED).is_err());
    assert_eq!(bed.live(), 1);
    // The owner sends a new one, and all of it is back.
    let own = crate::control::proxy_fingerprint(&bed.proxy).unwrap();
    let held = list::Keys::parse_body(list::unsigned(&good)).unwrap();
    let again = next(HOST, &[own], Some(&held), &Change::Servers, NOW + 1).unwrap();
    accept(&bed.proxy, &sign(&again, &bed.owner, NOW, &mut azul_crypto::rng::OsRng).unwrap(), NOW).unwrap();
    settle(&bed.site, &roomy(), NOW);
    assert_eq!(grants(&bed.site).len(), 1);
}

#[test]
fn the_next_number_is_above_all_that_was_here() {
    let bed = Bed::new();
    assert_eq!(next_version(&bed.site).unwrap(), 2);
    let secret = bed.key("GitHub", May::Live);
    let (path, mut signed) = bed.package(&secret, Do::Preview, 7, CLOSED);
    signed.ticket.link = Some(Link { token: token_hash(HOST, "x"), until: NOW + 60 });
    take_in(&bed.site, &roomy(), NOW, &path, &signed).unwrap();
    assert_eq!(next_version(&bed.site).unwrap(), 8);
    let _ = SITE;
}
