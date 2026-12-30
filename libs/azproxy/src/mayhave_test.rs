use azdrive_cli::tools::perm;
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{in_network, keyset, link, link_of, server_at, Keyset, HOST},
    netsite::NetworkSite,
    peers::takes::tests::deploy,
    plan::Mode,
    records::generate_control_key,
    serverlist,
};

const NOW: u64 = 1_800_000_000;
/// A name that nobody has.
const NOBODY: &str = "nobody.example.org";

/// Two servers of the network `main`. The first one has the site [`HOST`], and a word of the network `clinic` about it.
struct Bed {
    dir: TempDir,
    owner: SigningKeys,
    keys: Keyset,
    here: Store,
    other: Store,
}

impl Bed {
    fn new() -> Bed {
        let dir = TempDir::new("azproxy-mayhave");
        let (_, owner) = generate_control_key(&mut OsRng).unwrap();
        let (here, other) = (Store::new(dir.path().join("here")), Store::new(dir.path().join("other")));
        in_network("main", 1, &owner, &[("here", &here), ("other", &other)]);
        let bed = Bed { dir, owner, keys: keyset(), here, other };
        deploy(&bed.dir, &bed.here, &bed.keys, 1, b"<h1>one</h1>");
        // No server takes a text of another network. One that lies here all the same is no word about this one.
        let text = NetworkSite { origin: [0x55; 16], issued: NOW - 1, ..bed.word("clinic") };
        perm::make_private_dir(&netsite::dir(&bed.here)).unwrap();
        perm::write_file(&netsite::dir(&bed.here).join(format!("{HOST}.txt")), netsite::sign(&text, &bed.owner, NOW, &mut OsRng).unwrap().as_bytes(), 0o600, true).unwrap();
        bed
    }

    /// "The site is on the network `network`."
    fn word(&self, network: &str) -> NetworkSite {
        NetworkSite { network: network.to_string(), origin: crate::fixtures::ORIGIN, list: 1, host: HOST.to_string(), publisher: self.keys.owner.publisher(), mode: Mode::Auto, closed: false, approval: None, start: None, gone: false, issued: NOW }
    }

    /// The owner says of the site what `change` makes of "it is on the network `network`".
    fn says(&self, network: &str, change: impl FnOnce(&mut NetworkSite)) {
        let mut site = self.word(network);
        change(&mut site);
        netsite::accept(&self.here, &netsite::sign(&site, &self.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    }

    fn site(&self) -> Store {
        self.here.site(HOST).unwrap()
    }

    /// The site has settings that do not name the other server.
    fn close(&self) {
        let file = access::file(&self.site());
        perm::make_private_dir(file.parent().unwrap()).unwrap();
        perm::write_file(&file, b"settings that name nobody\n", 0o600, true).unwrap();
    }

    /// What `look` finds of what the other server may have.
    fn with<T>(&self, look: impl FnOnce(&Peer<'_>) -> T) -> T {
        let list = serverlist::mine(&self.here).unwrap().unwrap();
        look(&Peer::of(&self.here, &list, &link_of(&self.other), NOW).unwrap())
    }

    fn live(&self) -> String {
        self.with(|peer| peer.live_text())
    }

    /// Everything that the other server gets when it asks for `host` by name.
    fn gets(&self, host: &str) -> Vec<&'static str> {
        let name = self.site().versions()[0].clone();
        let root = azlin_sdt::text::unhex::<32>(name.split_once('-').unwrap().1).unwrap();
        self.with(|peer| {
            let site = peer.site(host);
            let of_site = |has: &dyn Fn(&Shared<'_>) -> bool| site.as_ref().is_some_and(has);
            [
                ("file", of_site(&|site| site.file(1).is_some())),
                ("settings", of_site(&|site| site.settings().is_some())),
                ("deploys", of_site(&|site| site.deploys().is_some())),
                ("build", of_site(&|site| site.build(&root).is_some())),
                ("certificate", of_site(&|site| site.certificate().is_some())),
                ("site", peer.site_word(host).is_some()),
                ("release", peer.release(host).is_some()),
                ("pause", peer.pause(host).is_some()),
            ]
            .into_iter()
            .filter_map(|(what, has)| has.then_some(what))
            .collect()
        })
    }
}

/// Somebody took over the other server of `main`. The owner put the site on `clinic` alone, and later only some visitors may see it.
#[test]
fn a_server_of_one_network_hears_of_a_site_of_another_one_what_it_hears_of_a_name_that_does_not_exist() {
    let bed = Bed::new();
    for closed in [false, true] {
        if closed {
            bed.close();
        }
        assert_eq!(bed.live(), "", "closed: {closed}");
        for host in [HOST, NOBODY] {
            assert!(bed.gets(host).is_empty(), "{host}, closed: {closed}: {:?}", bed.gets(host));
            assert!(bed.with(|peer| matches!(peer.may_have(host), MayHave::Nothing)), "{host}, closed: {closed}");
        }
    }
}

/// The owner took the other server off the list, or the one that asks was never on it.
#[test]
fn a_server_that_the_list_does_not_name_may_have_nothing_at_all() {
    let bed = Bed::new();
    bed.says("main", |_| ());
    let list = serverlist::mine(&bed.here).unwrap().unwrap();
    assert!(Peer::of(&bed.here, &list, &link(9), NOW).is_none());
    let list = in_network("main", 2, &bed.owner, &[("here", &bed.here)]);
    assert!(Peer::of(&bed.here, &list, &link_of(&bed.other), NOW).is_none());
}

/// This server went into another network, and its program of before still runs for a second. RED when that program goes on giving the sites to the servers of the
/// network that it left.
#[test]
fn a_program_whose_network_is_over_gives_nothing_to_the_servers_of_that_network() {
    let dir = TempDir::new("azproxy-mayhave");
    let base = rooms::Base::new(dir.path().join("here"));
    drop(base.begin(&mut OsRng).unwrap());
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let other = Store::new(dir.path().join("other"));
    let list = in_network("main", 1, &owner, &[("here", &server_at(base.root())), ("other", &other)]);
    let here = server_at(base.root());
    assert!(Peer::of(&here, &list, &link_of(&other), NOW).is_some());
    drop(base.enter(rooms::Whose::Network([0x77; 16]), rooms::PATIENCE, &|_| Ok(())).unwrap());
    assert!(Peer::of(&here, &list, &link_of(&other), NOW).is_none());
}

#[test]
fn a_server_of_the_network_of_the_site_gets_it_and_a_closed_one_only_when_the_settings_name_it() {
    let bed = Bed::new();
    assert_eq!((bed.live(), bed.gets(HOST)), (String::new(), Vec::new()), "the owner gave the site to this server alone");
    bed.says("main", |_| ());
    assert_eq!((bed.live(), bed.gets(HOST)), (format!("{HOST} 1\n"), vec!["file", "site"]));
    bed.close();
    // The word of the owner that the site is on the network goes to each server of it: that one makes the site, and shows nothing before the settings.
    assert_eq!((bed.live(), bed.gets(HOST)), (format!("closed {HOST}\n"), vec!["site"]));
}

#[test]
fn a_site_is_closed_by_the_text_of_the_owner_before_its_settings_are_here_and_by_the_mark_after_they_are_lost() {
    let bed = Bed::new();
    bed.says("main", |site| site.closed = true);
    assert_eq!(bed.live(), format!("closed {HOST}\n"));
    bed.says("main", |site| site.issued = NOW + 1);
    assert_eq!(bed.live(), format!("{HOST} 1\n"));
    access::mark(&bed.site(), crate::service_state::Word::Ready, 1, "", NOW).unwrap();
    assert_eq!(bed.live(), format!("closed {HOST}\n"));
}

#[test]
fn a_site_that_the_owner_took_away_from_the_network_is_no_site_of_it_and_a_text_that_cannot_be_read_says_the_same() {
    let bed = Bed::new();
    bed.says("main", |_| ());
    bed.says("main", |site| (site.gone, site.issued) = (true, NOW + 1));
    // That it is gone is told to the others: they take it away too.
    assert_eq!((bed.live(), bed.gets(HOST)), (String::new(), vec!["site"]));
    std::fs::write(netsite::dir(&bed.here).join(format!("{HOST}.txt")), b"half a te").unwrap();
    assert_eq!((bed.live(), bed.gets(HOST)), (String::new(), Vec::new()));
    // And this server does not take it for a site that it has alone.
    let list = serverlist::mine(&bed.here).unwrap().unwrap();
    assert_eq!((of_network(&bed.here, &list, HOST), is_shared(&bed.here, &list, HOST)), (OfNetwork::NotRead, false));
    assert_eq!(of_network(&bed.here, &list, NOBODY), OfNetwork::No);
}

/// The network `main` was deleted and founded again, and this server is in the new one. The owner has said nothing about the site since: his word about the first `main` counts for as
/// little as the one about `clinic`.
#[test]
fn a_word_about_a_network_of_the_same_name_that_was_there_before_binds_nothing() {
    let bed = Bed::new();
    bed.says("main", |_| ());
    let mut list = serverlist::mine(&bed.here).unwrap().unwrap();
    assert_eq!(of_network(&bed.here, &list, HOST), OfNetwork::Yes);
    list.origin = [0x77; 16];
    assert_eq!(of_network(&bed.here, &list, HOST), OfNetwork::No);
    let other = Peer::of(&bed.here, &list, &link_of(&bed.other), NOW).unwrap();
    assert!(matches!(other.may_have(HOST), MayHave::Nothing) && other.live_text().is_empty() && other.site_words().is_empty() && other.site_word(HOST).is_none());
}
