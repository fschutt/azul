use azdrive_cli::tools::perm;
use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    catchup::{
        answer,
        tests::{deploy, live_text, server},
        PREFIX,
    },
    fixtures::{keyset, link_of, Keyset},
    http::Body,
    netsite::NetworkSite,
    plan::Mode,
    proxylist::{accept, sign},
    records::generate_control_key,
};

const NOW: u64 = 1_800_000_000;
/// The site that is here, and a name that nobody has.
const HOST: &str = "site.example.org";
const NOBODY: &str = "nobody.example.org";
/// The addresses of this server and of the two others: one is in the network `agency` with it, the other one in the network `clinic`.
const HERE: &str = "203.0.113.1";
const AGENCY: &str = "203.0.113.2";
const CLINIC: &str = "203.0.113.3";

/// A server that is in two networks, and one other server of each.
struct Bed {
    dir: TempDir,
    owner: SigningKeys,
    keys: Keyset,
    here: Store,
    agency: Store,
    clinic: Store,
}

impl Bed {
    fn new() -> Bed {
        let dir = TempDir::new("azproxy-mayhave");
        let (public, owner) = generate_control_key(&mut OsRng).unwrap();
        let (here, agency, clinic) = (server(&dir, "here", &public), server(&dir, "agency", &public), server(&dir, "clinic", &public));
        let member = |name: &str, store: &Store, address: &str| proxylist::Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
        for (network, other, address) in [("agency", &agency, AGENCY), ("clinic", &clinic, CLINIC)] {
            let list = ProxyList { network: network.to_string(), serial: 1, issued: NOW, members: vec![member("here", &here, HERE), member(network, other, address)] };
            let signed = sign(&list, &owner, NOW, &mut OsRng).unwrap();
            accept(&here, &signed, NOW).unwrap();
        }
        let keys = keyset();
        deploy(&dir, &here, &keys, 1, b"<h1>one</h1>");
        Bed { dir, owner, keys, here, agency, clinic }
    }

    /// The owner says of the site what `change` makes of "it is on the network `network`".
    fn says(&self, network: &str, change: impl FnOnce(&mut NetworkSite)) {
        let mut site = NetworkSite { network: network.to_string(), host: HOST.to_string(), publisher: self.keys.owner.publisher(), mode: Mode::Auto, closed: false, approval: None, gone: false, issued: NOW };
        change(&mut site);
        netsite::accept(&self.here, &netsite::sign(&site, &self.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    }

    /// The site has settings that do not name any of the two others.
    fn close(&self) {
        let file = access::file(&self.here.site(HOST).unwrap());
        perm::make_private_dir(file.parent().unwrap()).unwrap();
        perm::write_file(&file, b"settings that name nobody\n", 0o600, true).unwrap();
    }

    /// The status and the bytes that the server `asker` of `network` gets for the question `what`. A sealed answer is opened by nobody here, so
    /// its bytes are left out.
    fn ask(&self, network: &str, asker: &Store, from: &str, what: &str) -> (u16, Vec<u8>) {
        let key = azlin_sdt::text::hex(&asker.bridge_public().unwrap());
        let answer = answer(&self.here, &format!("{PREFIX}{network}/{key}/{what}"), Some(from.parse().unwrap()), &mut OsRng, NOW).unwrap();
        match answer.body {
            Body::Bytes(bytes) if answer.status != 200 => (answer.status, bytes),
            _ => (answer.status, Vec::new()),
        }
    }

    fn live(&self, network: &str, asker: &Store, from: &str) -> String {
        live_text(&self.here, network, &asker.bridge_public().unwrap(), from)
    }
}

/// Every question that names a site.
fn questions(host: &str, root: &str) -> Vec<String> {
    ["file/HOST/1", "access/HOST", "release/HOST", "pause/HOST", "deploys/HOST", "build/HOST/ROOT", "site/HOST", "certificate/HOST"].iter().map(|what| what.replace("HOST", host).replace("ROOT", root)).collect()
}

/// Somebody took over the other server of `agency`. The site belongs to `clinic` alone, and only some visitors may see it.
#[test]
fn a_server_of_one_network_hears_of_a_site_of_another_one_what_it_hears_of_a_name_that_does_not_exist() {
    let bed = Bed::new();
    bed.says("clinic", |_| ());
    let root = bed.here.site(HOST).unwrap().versions()[0].split_once('-').unwrap().1.to_string();
    for closed in [false, true] {
        if closed {
            bed.close();
        }
        assert_eq!(bed.live("agency", &bed.agency, AGENCY), "", "closed: {closed}");
        for (asked, nobody) in questions(HOST, &root).iter().zip(questions(NOBODY, &root)) {
            assert_eq!(bed.ask("agency", &bed.agency, AGENCY, asked), bed.ask("agency", &bed.agency, AGENCY, &nobody), "{asked}, closed: {closed}");
            assert_eq!(bed.ask("agency", &bed.agency, AGENCY, asked).0, 404, "{asked}, closed: {closed}");
        }
        // Nor does it hear more when it asks as a server of the network that it is not in.
        assert_eq!(bed.ask("clinic", &bed.agency, AGENCY, &format!("file/{HOST}/1")).0, 403);
    }
}

#[test]
fn a_server_of_the_network_of_the_site_gets_it_and_a_closed_one_only_when_the_settings_name_it() {
    let bed = Bed::new();
    let file = format!("file/{HOST}/1");
    assert_eq!((bed.live("clinic", &bed.clinic, CLINIC), bed.ask("clinic", &bed.clinic, CLINIC, &file).0), (String::new(), 404), "the owner gave the site to this server alone");
    bed.says("clinic", |_| ());
    assert_eq!((bed.live("clinic", &bed.clinic, CLINIC), bed.ask("clinic", &bed.clinic, CLINIC, &file).0), (format!("{HOST} 1\n"), 200));
    bed.close();
    assert_eq!((bed.live("clinic", &bed.clinic, CLINIC), bed.ask("clinic", &bed.clinic, CLINIC, &file).0), (format!("closed {HOST}\n"), 404));
    // The word of the owner that the site is on the network goes to each server of it: that one makes the site, and shows nothing before the settings.
    assert_eq!(bed.ask("clinic", &bed.clinic, CLINIC, &format!("site/{HOST}")).0, 200);
}

#[test]
fn a_site_is_closed_by_the_text_of_the_owner_before_its_settings_are_here_and_by_the_mark_after_they_are_lost() {
    let bed = Bed::new();
    bed.says("clinic", |site| site.closed = true);
    assert_eq!(bed.live("clinic", &bed.clinic, CLINIC), format!("closed {HOST}\n"));
    bed.says("clinic", |site| site.issued = NOW + 1);
    assert_eq!(bed.live("clinic", &bed.clinic, CLINIC), format!("{HOST} 1\n"));
    access::mark(&bed.here.site(HOST).unwrap(), crate::service_state::Word::Ready, 1, "", NOW).unwrap();
    assert_eq!(bed.live("clinic", &bed.clinic, CLINIC), format!("closed {HOST}\n"));
}

#[test]
fn a_site_that_the_owner_took_away_from_the_network_is_no_site_of_it_and_a_text_that_cannot_be_read_says_the_same() {
    let bed = Bed::new();
    bed.says("clinic", |_| ());
    bed.says("clinic", |site| (site.gone, site.issued) = (true, NOW + 1));
    assert_eq!((bed.live("clinic", &bed.clinic, CLINIC), bed.ask("clinic", &bed.clinic, CLINIC, &format!("file/{HOST}/1")).0), (String::new(), 404));
    std::fs::write(netsite::dir(bed.here.root()).join("clinic").join(format!("{HOST}.txt")), b"half a te").unwrap();
    assert_eq!(bed.live("clinic", &bed.clinic, CLINIC), "");
    assert!(bed.dir.path().is_dir());
}
