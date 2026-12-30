//! A server was moved from network A to network B. Which copy of a site its visitors get, and what the copy of A may still do.

use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands::{make_keys, Keys},
    fixtures::{authored, container_with, keyset, server_at, Keyset, HOST, SITE},
    limits::Limits,
    netsite::NetworkSite,
    peers::{
        seat::{Said, Seat},
        secrets::mark_made,
    },
    records::{generate_control_key, public_text},
    serverlist::Origin,
    store::rooms::Whose,
    visitor::access::{Access, Member, Mode, Settings},
};

const NOW: u64 = 1_800_000_000;
pub(crate) const A: Origin = [0xa0; 16];
pub(crate) const B: Origin = [0xb0; 16];
pub(crate) const UPLOADS: &str = "\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 10\n";
const CACHE: &str = "\n[[run.mount]]\nguest = \"/data/cache\"\npersist = \"cache\"\nquota_mb = 10\npreview = \"empty\"\n";

pub(crate) struct Bed {
    dir: TempDir,
    base: Base,
    owner: SigningKeys,
    keys: Keyset,
}

/// A server with its keys that trusts the owner and is in network A.
pub(crate) fn bed() -> Bed {
    let dir = TempDir::new("azproxy-served");
    let base = Base::new(dir.path().join("state"));
    let _first = base.begin(&mut OsRng).unwrap();
    // The server can run apps.
    fs::write(base.root().join("azrun.sock"), "").unwrap();
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    make_keys(&server_at(base.root()), Keys::Missing, &mut Vec::new()).unwrap();
    let _trusted = crate::control::trust(&server_at(base.root()), &public_text(&owner.verify_keys()), false).unwrap();
    let bed = Bed { dir, base, owner, keys: keyset() };
    bed.goes_to(A);
    bed
}

/// The lines of `sdt.toml` for an app with these mounts.
fn app(mounts: &str) -> String {
    format!("\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\n{mounts}", "f2".repeat(32))
}

impl Bed {
    /// The server is the only one of the network, which is called `main` whatever its id is.
    pub(crate) fn goes_to(&self, network: Origin) -> Store {
        let puts_the_list = |new: &Store| {
            let list = crate::serverlist::ServerList { origin: network, members: vec![crate::fixtures::member_of("a", new, "203.0.113.1")], ..crate::fixtures::no_servers("main") };
            perm::make_private_dir(&crate::serverlist::dir(new)).unwrap();
            fs::write(crate::serverlist::file(new, "main"), crate::fixtures::signed_list(&list, &self.owner)).unwrap();
            Ok::<(), Failure>(())
        };
        self.base.enter(Whose::Network(network), crate::store::rooms::PATIENCE, &puts_the_list).unwrap().store().clone()
    }

    fn goes_to_no_network(&self) {
        let _room = self.base.enter(crate::store::rooms::no_network(&mut OsRng).unwrap(), crate::store::rooms::PATIENCE, &|_| Ok(())).unwrap();
    }

    pub(crate) fn now(&self) -> Store {
        server_at(self.base.root())
    }

    fn id(&self) -> String {
        crate::control::proxy_fingerprint(&self.now()).unwrap()
    }

    /// The file of `version`. `more` are further lines of its `sdt.toml`.
    fn file(&self, version: u64, more: &str) -> std::path::PathBuf {
        let text = if more.contains("[run]") { authored(more).replace("kind = \"static\"", "kind = \"wasix\"") } else { authored(more) };
        let (bytes, _) = container_with(&self.keys, &text, SITE, version, &[("index.html", b"hello")]);
        let path = self.dir.path().join(format!("push-{version}.sdt"));
        fs::write(&path, bytes).unwrap();
        path
    }

    /// The owner publishes `version` in the network of now.
    fn publishes(&self, version: u64, more: &str) {
        crate::push::accept(&self.now().ensure_site(HOST).unwrap(), &Limits::default(), NOW, &self.file(version, more), crate::push::Put::AsSet).unwrap();
    }

    pub(crate) fn publishes_app(&self, version: u64, mounts: &str) {
        self.publishes(version, &app(mounts));
    }

    /// The version that visitors get and whether its copy is one of before; `None` when no copy answers.
    pub(crate) fn shown(&self) -> Option<(u64, bool)> {
        let copy = Served::look(&self.now()).unwrap().copy(HOST).unwrap()?;
        let version = live_of(copy.site()).map_or(0, |(version, _)| version);
        Some((version, matches!(copy, Copy::Before(_))))
    }

    pub(crate) fn old(&self) -> OldSite {
        Served::look(&self.now()).unwrap().before(HOST).unwrap().unwrap()
    }

    fn pauses(&self, network: Origin, paused: bool, issued: u64) {
        let store = self.now();
        let pause = crate::pause::Pause { network: "main".to_string(), origin: network, host: HOST.to_string(), paused, issued };
        let text = crate::pause::sign(&pause, &self.owner, NOW, &mut OsRng).unwrap();
        perm::make_private_dir(&store.room_root().join("pauses")).unwrap();
        fs::write(store.room_root().join("pauses").join(format!("{HOST}.txt")), text).unwrap();
    }

    /// Only these people may see the site, by an order in the network of now.
    fn lets_in(&self, people: &[&str], signed_out: u64) {
        let team = people.iter().map(|name| Member { id: (*name).to_string(), name: (*name).to_string(), email: format!("{name}@example.org"), groups: Vec::new() }).collect();
        let settings = Settings { mode: Mode::Team, team, ..Settings::default() };
        let access = Access { signed_out, ..Access::first(HOST, vec![crate::serverlist::here(&self.now()).unwrap()], settings, NOW, &mut OsRng).unwrap() };
        let text = crate::visitor::access::sign(&access, &self.owner, NOW, &mut OsRng).unwrap();
        let _taken = access::accept(&self.now(), &text, access::From::Owner(&Limits::default()), NOW).unwrap();
    }
}

#[test]
fn the_copy_of_before_answers_until_the_first_version_is_live_and_never_again() {
    let bed = bed();
    bed.publishes(7, "");
    assert_eq!(bed.shown(), Some((7, false)));
    let b = bed.goes_to(B);
    assert_eq!(bed.shown(), Some((7, true)));
    b.ensure_site(HOST).unwrap();
    assert_eq!(bed.shown(), Some((7, true)), "an empty folder is no site yet");
    // The numbers of the two networks have nothing to do with each other.
    bed.publishes(1, "");
    assert_eq!(bed.shown(), Some((1, false)));
    end_before(&bed.now(), HOST).unwrap();
    fs::remove_file(b.site(HOST).unwrap().current_file()).unwrap();
    assert_eq!(bed.shown(), Some((0, false)), "the site of now is broken, and the copy of before does not come back");
    fs::remove_dir_all(b.site(HOST).unwrap().root()).unwrap();
    assert_eq!(bed.shown(), None);
}

#[test]
fn the_status_names_the_sites_that_visitors_still_get_from_before() {
    let bed = bed();
    let status = || {
        let (mut out, config) = (Vec::new(), crate::config::Config { root: bed.base.root().to_path_buf(), ..crate::config::Config::default() });
        crate::commands::status(&bed.now(), &config, &Limits::default(), NOW, None, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    bed.publishes(7, "");
    assert!(!status().contains("from before"), "{}", status());
    bed.goes_to(B);
    assert!(status().contains(&format!("from before   {HOST}: visitors get the copy from the network before")), "{}", status());
    bed.publishes(1, "");
    assert!(!status().contains("from before"), "{}", status());
}

/// The server went on to a third network, or back to the first one, or into a network of the same name that was founded again.
#[test]
fn the_last_copy_that_answered_goes_on_in_each_further_network() {
    let bed = bed();
    bed.publishes(7, "");
    let b = bed.goes_to(B);
    bed.publishes(1, "");
    end_before(&b, HOST).unwrap();
    for network in [[0xc0; 16], A, B] {
        bed.goes_to(network);
        assert_eq!(bed.shown(), Some((1, true)));
    }
    // One network never had a live version: the server left it before that.
    let bed = self::bed();
    bed.publishes(7, "");
    bed.goes_to(B).ensure_site(HOST).unwrap();
    bed.goes_to(A);
    assert_eq!(bed.shown(), Some((7, true)));
}

/// RED when the person reads "is live" about a version that no visitor gets.
#[test]
fn accept_says_that_visitors_still_get_the_site_from_before() {
    let bed = bed();
    bed.publishes_app(7, UPLOADS);
    bed.goes_to(B);
    let mut out = Vec::new();
    crate::push::accept_report(&bed.now().ensure_site(HOST).unwrap(), &Limits::default(), NOW, &bed.file(1, &app(UPLOADS)), crate::push::Put::AsSet, &mut out).unwrap();
    let said = String::from_utf8(out).unwrap();
    assert!(!said.contains("is live") && said.contains("visitors still get the site from the network before") && said.contains(&format!("azproxy site uploads {HOST} --from-before")), "{said}");
    assert_eq!(bed.shown(), Some((7, true)));
}

/// Both networks are called `main`: the owner moved the server, or deleted the network and founded it again. RED when something of the first one opens or shuts the
/// site in the second one: a high version number, the settings of the sign-in, a pause, the ACME account, the keys of a CI.
#[test]
fn nothing_of_one_network_counts_in_the_next_one_of_the_same_name() {
    use crate::deploykey::{list::{self, May}, owner::{next, Change, Wish}, Secret};
    let bed = bed();
    bed.publishes(7, "");
    bed.lets_in(&["anna"], 0);
    let a = bed.now();
    let id = Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap();
    let keys = next(HOST, &[crate::serverlist::here(&a).unwrap()], None, &Change::Add { id, wish: Wish::new("ci", May::Live) }, NOW).unwrap();
    let (keys, access_text) = (list::sign(&keys, &bed.owner, NOW, &mut OsRng).unwrap(), access::held_text(&a.site(HOST).unwrap()).unwrap().unwrap());
    let pause = crate::pause::Pause { network: "main".to_string(), origin: A, host: HOST.to_string(), paused: true, issued: NOW };
    let pause = crate::pause::sign(&pause, &bed.owner, NOW, &mut OsRng).unwrap();
    let _paused = crate::pause::accept(&a, &pause, NOW).unwrap();
    let account = crate::acme::AccountName::of(&"a0".repeat(16), crate::acme::LETS_ENCRYPT).unwrap();
    let key = crate::acme::new_key(&mut OsRng).unwrap();
    crate::acme_site::keep_account(&a, &account, &crate::acme::key_pem(&key), &crate::acme::thumbprint(&key)).unwrap();
    assert!(crate::pause::held(&a, HOST).is_some_and(|pause| pause.paused) && a.acme_account_file(&account).exists());

    let b = bed.goes_to(B);
    bed.publishes(1, "");
    let site = b.site(HOST).unwrap();
    assert_eq!(bed.shown(), Some((1, false)), "version 1 is no older one here");
    assert!(access::held_text(&site).unwrap().is_none() && crate::pause::held(&b, HOST).is_none() && !b.acme_account_file(&account).exists());
    // Somebody sends what was signed for the first network again.
    assert_eq!(access::accept(&b, &access_text, access::From::Owner(&Limits::default()), NOW).unwrap_err().code, "access-network");
    assert_eq!(list::accept(&b, &keys, NOW).unwrap_err().code, "deploy-network");
    assert!(crate::pause::accept(&b, &pause, NOW).is_err());
    assert!(access::held_text(&site).unwrap().is_none() && crate::pause::held(&b, HOST).is_none());
}

#[test]
fn a_site_that_the_owner_took_away_ends_every_copy() {
    let bed = bed();
    bed.publishes(7, "");
    bed.goes_to(B);
    crate::control::remove_site(&bed.now(), HOST, NOW, NOW).unwrap();
    assert_eq!(bed.shown(), None);
    bed.goes_to([0xc0; 16]);
    assert_eq!(bed.shown(), None, "nor in the next network");
}

#[test]
fn the_word_that_the_site_is_gone_from_the_network_ends_the_copy_of_before() {
    let bed = bed();
    bed.publishes(7, "");
    let b = bed.goes_to(B);
    let site = NetworkSite { network: "main".to_string(), origin: B, list: 1, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Staged, closed: false, approval: None, start: None, gone: true, issued: NOW };
    let folder = netsite::dir(&b);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(format!("{HOST}.txt")), netsite::sign(&site, &bed.owner, NOW, &mut OsRng).unwrap()).unwrap();
    assert_eq!(bed.shown(), None);
    // A text that nobody can read may say the same.
    fs::write(folder.join(format!("{HOST}.txt")), "damaged").unwrap();
    assert!(Served::look(&bed.now()).unwrap().copy(HOST).is_err());
}

/// The owner took the site out of network B, and then the server of A came into B with its copy. RED when the word from before ends this copy, which nobody took away.
#[test]
fn a_word_from_before_the_server_came_ends_no_copy() {
    for (signed_under, shown) in [(4, Some((7, true))), (5, None), (6, None)] {
        let bed = bed();
        bed.publishes(7, "");
        let own = crate::fixtures::member_of("a", &bed.now(), "203.0.113.1");
        let mut list = crate::fixtures::no_servers("main");
        (list.origin, list.serial, list.members) = (B, 5, vec![own]);
        // A server that is in a network goes out of it first.
        bed.goes_to_no_network();
        let _in = crate::serverlist::accept(&bed.now(), &crate::fixtures::signed_list(&list, &bed.owner)).unwrap();
        assert_eq!(crate::serverlist::entered_with(&bed.now()).unwrap(), 5);
        let gone = NetworkSite { network: "main".to_string(), origin: B, list: signed_under, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Staged, closed: false, approval: None, start: None, gone: true, issued: NOW };
        // The text comes from another server, at any time after the entry.
        let _said = netsite::apply(&bed.now(), &netsite::sign(&gone, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
        assert_eq!(bed.shown(), shown, "signed under list {signed_under}");
        // A version that the owner pushed meanwhile is not taken away by the old word either.
        bed.publishes(1, "");
        let _line = netsite::settle(&bed.now(), &Limits::default(), HOST, NOW).unwrap();
        assert_eq!(bed.shown(), Some((1, false)));
    }
}

/// One server of B was off and still says that the site is on, another one knows that it is gone. RED when the server that came later keeps the site for good
/// because it heard them in that order: the owner took it away, and visitors still get it.
#[test]
fn a_server_that_came_later_keeps_no_site_that_is_gone_from_the_network() {
    for on_first in [true, false] {
        let bed = bed();
        let own = crate::fixtures::member_of("a", &bed.now(), "203.0.113.1");
        let mut list = crate::fixtures::no_servers("main");
        (list.origin, list.serial, list.members) = (B, 5, vec![own]);
        bed.goes_to_no_network();
        let _in = crate::serverlist::accept(&bed.now(), &crate::fixtures::signed_list(&list, &bed.owner)).unwrap();
        let on = NetworkSite { network: "main".to_string(), origin: B, list: 3, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Auto, closed: false, approval: None, start: None, gone: false, issued: NOW };
        let gone = NetworkSite { list: 4, gone: true, issued: NOW + 1, ..on.clone() };
        let say = |site: &NetworkSite| {
            // drop: the earlier text is refused after the later one
            let _ = netsite::apply(&bed.now(), &netsite::sign(site, &bed.owner, NOW, &mut OsRng).unwrap(), NOW);
        };
        if on_first {
            say(&on);
            assert!(bed.now().site(HOST).unwrap().root().is_dir());
            bed.publishes(1, "");
            say(&gone);
        } else {
            say(&gone);
            say(&on);
        }
        let _line = netsite::settle(&bed.now(), &Limits::default(), HOST, NOW).unwrap();
        assert_eq!((bed.now().site_names(), bed.shown()), (Vec::new(), None), "on first: {on_first}");
    }
}

/// The server was off when the owner said that the shop begins without its files. RED when its app takes another order after the site is live in the network.
#[test]
fn the_app_of_a_copy_that_the_owner_gave_up_writes_no_more_when_the_site_is_live() {
    let bed = bed();
    bed.publishes_app(7, UPLOADS);
    let b = bed.goes_to(B);
    let says = |start: netsite::Start| {
        let site = NetworkSite { network: "main".to_string(), origin: B, list: 1, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Auto, closed: false, approval: None, start: Some(start), gone: false, issued: NOW };
        fs::create_dir_all(netsite::dir(&b)).unwrap();
        fs::write(netsite::dir(&b).join(format!("{HOST}.txt")), netsite::sign(&site, &bed.owner, NOW, &mut OsRng).unwrap()).unwrap();
    };
    says(netsite::Start::Empty);
    assert_eq!(bed.old().app(HOST), OldApp::Runs { jobs: true }, "no version is live in the network yet, so the old copy goes on whole");
    fs::create_dir_all(crate::released::dir(&b)).unwrap();
    fs::write(crate::released::dir(&b).join(format!("{HOST}.txt")), "a release").unwrap();
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)));
    says(netsite::Start::FromBefore(crate::records::fingerprint(&[7; 32])));
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)));
    says(netsite::Start::FromBefore(bed.id()));
    assert_eq!(bed.old().app(HOST), OldApp::Runs { jobs: true }, "its files are the ones that the site takes over");
    // The new version came, and the owner is told what is still there.
    says(netsite::Start::Empty);
    bed.publishes_app(1, UPLOADS);
    assert_eq!(bed.shown(), Some((1, false)));
    end_before(&b, HOST).unwrap();
    assert!(Served::look(&bed.now()).unwrap().left(HOST).unwrap().is_some_and(|old| old.has_its_files_here()));
    note_start(&b, HOST, Start::Brought).unwrap();
    assert!(Served::look(&bed.now()).unwrap().left(HOST).unwrap().is_none(), "the site has them");
}

#[test]
fn a_closed_site_waits_for_the_settings_of_its_sign_in() {
    let bed = bed();
    bed.publishes(7, "");
    let b = bed.goes_to(B);
    bed.publishes(1, "\n[access]\nmode = \"team\"\n");
    assert_eq!(waits(&b, HOST, &bed.old()), Some(Waits::ForItsSignIn));
    assert_eq!(bed.shown(), Some((7, true)));
    bed.lets_in(&["anna"], 0);
    assert_eq!(bed.shown(), Some((1, false)));
}

#[test]
fn the_owner_says_whether_uploads_and_made_secrets_come_along() {
    for (mounts, is_made, asks) in [(UPLOADS, false, true), (CACHE, false, false), (CACHE, true, true), ("", false, false)] {
        let bed = bed();
        bed.publishes_app(7, mounts);
        if is_made {
            let a = bed.now();
            fs::create_dir_all(a.secrets_dir().join(HOST)).unwrap();
            fs::write(a.secrets_dir().join(HOST).join("APP_KEY"), "made").unwrap();
            mark_made(&a, HOST, "APP_KEY", "made");
        }
        let b = bed.goes_to(B);
        bed.publishes_app(1, mounts);
        if !asks {
            assert_eq!(bed.shown(), Some((1, false)), "{mounts}");
            continue;
        }
        assert_eq!(waits(&b, HOST, &bed.old()), Some(Waits::ForTheAnswerAboutTheUploads), "{mounts}");
        assert_eq!(bed.shown(), Some((7, true)));
        fs::create_dir_all(b.room_root().join(START)).unwrap();
        fs::write(start_file(&b, HOST), "perhaps").unwrap();
        assert_eq!(bed.shown(), Some((7, true)), "an answer that nobody can read is none");
        note_start(&b, HOST, Start::Empty).unwrap();
        assert_eq!((start_of(&b, HOST).unwrap(), bed.shown()), (Some(Start::Empty), Some((1, false))));
    }
}

/// The owner signs the answer with the text of the site: it holds on every server of the network, also on one that has no such files.
#[test]
fn the_signed_answer_says_which_server_takes_its_files_over() {
    use netsite::Start as Signed;
    let bed = bed();
    bed.publishes_app(7, UPLOADS);
    let b = bed.goes_to(B);
    bed.publishes_app(1, UPLOADS);
    let folder = netsite::dir(&b);
    fs::create_dir_all(&folder).unwrap();
    let says = |start: Option<Signed>| {
        let site = NetworkSite { network: "main".to_string(), origin: B, list: 1, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Staged, closed: false, approval: None, start, gone: false, issued: NOW };
        fs::write(folder.join(format!("{HOST}.txt")), netsite::sign(&site, &bed.owner, NOW, &mut OsRng).unwrap()).unwrap();
        waits(&b, HOST, &bed.old())
    };
    assert_eq!(says(None), Some(Waits::ForTheAnswerAboutTheUploads));
    assert_eq!(says(Some(Signed::Empty)), None);
    assert_eq!(says(Some(Signed::FromBefore("0".repeat(32)))), None, "the files of another server count");
    assert_eq!(says(Some(Signed::FromBefore(bed.id()))), Some(Waits::ForTheUploads));
    assert_eq!(bed.shown(), Some((7, true)), "until they are copied");
    note_start(&b, HOST, Start::Brought).unwrap();
    assert_eq!(bed.shown(), Some((1, false)));
}

/// The app needs a password that a person sets. RED when the new version takes over without it: it does not start, and the copy that worked never comes back.
#[test]
fn a_site_waits_for_the_secrets_that_only_a_person_can_give_it() {
    let secrets = |names: [&str; 2]| format!("secrets = {names:?}\n\n[run.env]\n{}", names.map(|name| format!("{name} = \"${{secret:{name}}}\"\n")).concat());
    let sets = |store: &Store, name: &str| {
        fs::create_dir_all(store.secrets_dir().join(HOST)).unwrap();
        fs::write(store.secrets_dir().join(HOST).join(name), "a word of a person").unwrap();
    };
    for name in ["DB_PASSWORD", "SMTP_PASSWORD"] {
        let names = ["APP_KEY", name];
        let bed = bed();
        bed.publishes_app(7, &secrets(names));
        sets(&bed.now(), name);
        let b = bed.goes_to(B);
        bed.publishes_app(1, &secrets(names));
        assert_eq!(waits(&b, HOST, &bed.old()), Some(Waits::ForItsSecrets(vec![name.to_string()])), "azproxy makes APP_KEY itself");
        assert_eq!(bed.shown(), Some((7, true)));
        sets(&b, name);
        assert_eq!(bed.shown(), Some((1, false)));
    }
}

/// RED when a folder that cannot be read counts as one without secrets: nobody is asked then, and the app gets a new key that does not open its data.
#[test]
fn secrets_that_cannot_be_read_are_not_none() {
    let bed = bed();
    bed.publishes_app(7, "");
    let a = bed.now();
    fs::create_dir_all(a.secrets_dir().join(".made")).unwrap();
    fs::write(a.secrets_dir().join(".made").join(HOST), "a file where a folder has to be").unwrap();
    let b = bed.goes_to(B);
    bed.publishes_app(1, "");
    assert!(matches!(waits(&b, HOST, &bed.old()), Some(Waits::NotRead(_))));
    assert_eq!(bed.shown(), Some((7, true)));
}

/// The owner took the site out of the network before a version was live there, and puts it on it again later.
#[test]
fn a_site_that_was_taken_away_before_its_first_version_does_not_bring_the_copy_of_before_back() {
    let bed = bed();
    bed.publishes(7, "");
    let b = bed.goes_to(B);
    let says = |gone: bool, issued: u64| {
        let site = NetworkSite { network: "main".to_string(), origin: B, list: 1, host: HOST.to_string(), publisher: bed.keys.owner.publisher(), mode: crate::plan::Mode::Staged, closed: false, approval: None, start: None, gone, issued };
        fs::create_dir_all(netsite::dir(&b)).unwrap();
        fs::write(netsite::dir(&b).join(format!("{HOST}.txt")), netsite::sign(&site, &bed.owner, NOW, &mut OsRng).unwrap()).unwrap();
        netsite::settle(&b, &Limits::default(), HOST, NOW).unwrap();
    };
    says(true, NOW);
    assert_eq!(bed.shown(), None);
    says(false, NOW + 5);
    assert_eq!(bed.shown().filter(|(_, is_of_before)| *is_of_before), None);
}

#[test]
fn a_pause_in_any_of_the_networks_holds_the_copy_of_before() {
    let bed = bed();
    bed.publishes(7, "");
    bed.pauses(A, true, NOW);
    bed.goes_to(B);
    let paused = Some("the owner paused it".to_string());
    assert_eq!(bed.old().shut(&[], NOW), paused, "paused in the network from before");
    // The site goes on in B. That opens nothing in the copy of A.
    bed.pauses(B, false, NOW + 1);
    assert_eq!(bed.old().shut(&[], NOW), paused);

    let bed = self::bed();
    bed.publishes(7, "");
    bed.goes_to(B);
    assert_eq!(bed.old().shut(&[], NOW), None);
    bed.pauses(B, true, NOW);
    assert_eq!(bed.old().shut(&[], NOW), paused, "paused in the network of now, before the first version of it");
    fs::write(bed.now().room_root().join("pauses").join(format!("{HOST}.txt")), "damaged").unwrap();
    assert_eq!(bed.old().shut(&[], NOW), paused);
}

#[test]
fn who_may_see_the_site_in_the_network_of_now_holds_for_the_copy_of_before() {
    let bed = bed();
    bed.publishes(7, "\n[access]\nmode = \"team\"\n");
    bed.lets_in(&["anna", "ben"], 0);
    bed.goes_to(B);
    assert_eq!(bed.old().shut(&[], NOW), None);
    bed.lets_in(&["anna", "ben", "carl"], 0);
    assert_eq!(bed.old().shut(&[], NOW), None, "more people: the copy of before keeps its own two");
    let other = self::bed();
    other.publishes(7, "\n[access]\nmode = \"team\"\n");
    other.lets_in(&["anna", "ben"], 0);
    other.goes_to(B);
    other.lets_in(&["anna"], NOW - 5);
    assert!(other.old().shut(&[], NOW).unwrap().contains("stricter"), "ben is out, and the copy of before would let him in");
    assert_eq!(other.old().signed_out(NOW), NOW - 5);
    // A copy that is open to everybody is no place for a site that was closed.
    let open = self::bed();
    open.publishes(7, "");
    open.goes_to(B);
    open.lets_in(&["anna"], 0);
    assert!(open.old().shut(&[], NOW).is_some());
}

#[test]
fn the_app_of_a_copy_of_before_runs_only_where_its_files_are() {
    let bed = bed();
    bed.publishes_app(7, UPLOADS);
    let a = bed.now();
    bed.goes_to(B);
    assert_eq!(bed.old().app(HOST), OldApp::Runs { jobs: true }, "no other server was in that network");
    // The list of A names another server too.
    let bed = self::bed();
    bed.publishes_app(7, UPLOADS);
    drop(a);
    let a = bed.now();
    let mut list = crate::fixtures::no_servers("main");
    list.origin = A;
    list.members = vec![crate::fixtures::member_of("a", &a, "203.0.113.1"), crate::serverlist::Member { id: "0".repeat(32), name: "b".to_string(), ..crate::fixtures::member_of("b", &a, "203.0.113.2") }];
    perm::make_private_dir(&a.room_root().join("network")).unwrap();
    fs::write(a.room_root().join("network/main.txt"), crate::fixtures::signed_list(&list, &bed.owner)).unwrap();
    bed.goes_to(B);
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)), "nobody had said where its files are");
    let seat = |server: String| Seat { number: 1, server, said: Said::Given };
    fs::create_dir_all(crate::peers::seat::file(&a, HOST).parent().unwrap()).unwrap();
    for (server, expected) in [(bed.id(), Some(OldApp::Runs { jobs: true })), ("1".repeat(32), None)] {
        let seat = seat(server);
        fs::write(crate::peers::seat::file(&a, HOST), format!("azproxy-seat 1\nnumber {}\nserver {}\nsaid {}\n", seat.number, seat.server, seat.said.word())).unwrap();
        match expected {
            Some(app) => assert_eq!(bed.old().app(HOST), app),
            None => assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_))),
        }
    }
    // The other server was taken out of A later. It runs the app with the files all the same.
    list.members.truncate(1);
    fs::write(a.room_root().join("network/main.txt"), crate::fixtures::signed_list(&list, &bed.owner)).unwrap();
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)));
    fs::remove_file(crate::peers::seat::file(&a, HOST)).unwrap();
    assert_eq!(bed.old().app(HOST), OldApp::Runs { jobs: true }, "nobody else ever had it");
}

#[test]
fn the_certificate_of_before_is_shown_until_there_is_a_new_one() {
    let bed = bed();
    bed.publishes(7, "");
    let a = bed.now();
    let b = bed.goes_to(B);
    let places = Served::look(&b).unwrap().certificates(HOST);
    assert_eq!(places.iter().map(Store::root).collect::<Vec<_>>()[..2], [b.site(HOST).unwrap().root(), a.site(HOST).unwrap().root()]);
    assert!(!bed.old().orders_no_certificate());
    fs::write(b.ensure_site(HOST).unwrap().acme_file(), "settings").unwrap();
    assert!(bed.old().orders_no_certificate(), "the network of now has its own account for the host");
}

#[test]
fn a_folder_that_cannot_be_listed_is_not_a_server_without_copies_of_before() {
    let bed = bed();
    bed.publishes(7, "");
    bed.goes_to(B);
    let now = bed.now();
    fs::rename(bed.base.root().join("now"), bed.base.root().join("away")).unwrap();
    assert!(Served::look(&now).is_err());
}
