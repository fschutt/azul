//! What a server gives to the others of its network, asked as it is over a link but without one: the server `a` has the site and is asked by `b`, which is in its network,
//! and by a server that is not.

use std::collections::BTreeSet;

use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{keyset, link, link_of, signed_list, Keyset, HOST},
    netsite::{self, NetworkSite},
    pause::{self, Pause},
    peers::{
        joined::Joined,
        takes::tests::{deploy, on_network, servers},
    },
    serverlist,
};

const NOW: u64 = 1_800_000_000;

struct Bed {
    dir: TempDir,
    owner: SigningKeys,
    keys: Keyset,
    a: Store,
    b: Store,
    /// The network as `a` has it.
    joined: Joined,
}

impl Bed {
    /// Version 1 of the site is live on `a`, and `a` has just started.
    fn new() -> Bed {
        let dir = TempDir::new("azproxy-shares");
        let ([a, b], owner) = servers(&dir, ["a", "b"]);
        let clock: Clock = std::sync::Arc::new(|| NOW);
        let joined = Joined::of(&a, "main", &clock).unwrap();
        let bed = Bed { dir, owner, keys: keyset(), a, b, joined };
        deploy(&bed.dir, &bed.a, &bed.keys, 1, b"<h1>one</h1>");
        bed.says(|_| ());
        bed
    }

    /// The same after `b` has said which list it has.
    fn confirmed() -> Bed {
        let bed = Bed::new();
        bed.b_compares();
        bed
    }

    fn b_compares(&self) {
        let question = serverlist::kept(&self.b, "main").unwrap().question();
        assert!(matches!(self.joined.net.answer(&link_of(&self.b), &question), Some(("same", _))), "both hold one list");
    }

    /// The owner says of the site what `change` makes of "it is on the network".
    fn says(&self, change: impl FnOnce(&mut NetworkSite)) {
        netsite::accept(&self.a, &on_network(&self.keys, &self.owner, change), NOW).unwrap();
    }

    /// What `from` hears to `give WORDS`.
    fn gives(&self, from: &Id, words: &str) -> (&'static str, String) {
        let (first, body) = self.joined.shares.answer(&self.joined.net, from, &words.split(' ').collect::<Vec<_>>());
        (first, String::from_utf8(body.to_vec()).unwrap())
    }

    fn b_hears(&self, words: &str) -> (&'static str, String) {
        self.gives(&link_of(&self.b), words)
    }

    /// The digest that `b` gets for the version `version` of `host`.
    fn digest(&self, host: &str, version: u64) -> String {
        let (first, words) = self.b_hears(&format!("file {host} {version}"));
        assert_eq!(first, OK, "{words}");
        words.split(' ').next().unwrap().to_string()
    }

    /// What `from` hears to the three questions about the file with this digest.
    fn file(&self, from: &Id, digest: &str) -> [&'static str; 3] {
        [format!("sheet {digest}"), format!("has {digest}"), format!("piece {digest} 0")].map(|question| self.joined.net.answer(from, format!("mesh-file {question}").as_bytes()).unwrap().0)
    }

    fn signed_file(&self, host: &str) -> PathBuf {
        let site = self.a.site(host).unwrap();
        site.versions_dir().join(&site.versions()[0]).join(crate::store::SIGNED_FILE)
    }

    fn on_the_shelf(&self) -> BTreeSet<Digest> {
        self.joined.net.shelf.ids("main")
    }
}

/// Every question that has an answer.
fn all_words() -> Vec<String> {
    let root = "ab".repeat(32);
    let of_site = ["access", "site", "release", "pause", "deploys", "certificate"].map(|word| format!("{word} {HOST}"));
    let files = [format!("file {HOST} 1"), format!("build {HOST} {root}")];
    ["live", "sites", "releases", "pauses"].map(str::to_string).into_iter().chain(of_site).chain(files).collect()
}

/// `a` was off for a week. It does not know yet whether `b` was taken off the list in that time, and says so instead of an answer.
#[test]
fn a_server_that_has_just_started_gives_nothing_before_another_one_has_confirmed_its_list() {
    let bed = Bed::new();
    for words in all_words() {
        assert_eq!(bed.b_hears(&words), (WAIT, String::new()), "{words}");
    }
    assert!(bed.on_the_shelf().is_empty());
    bed.b_compares();
    let given: Vec<String> = all_words().into_iter().filter(|words| bed.b_hears(words).0 == OK).collect();
    assert_eq!(given, ["live".to_string(), "sites".to_string(), "releases".to_string(), "pauses".to_string(), format!("site {HOST}"), format!("file {HOST} 1")]);
}

#[test]
fn a_server_that_is_not_on_the_list_gets_nothing_not_even_a_word_of_the_owner() {
    let bed = Bed::confirmed();
    let word = Pause { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: HOST.to_string(), paused: true, issued: NOW };
    pause::accept(&bed.a, &pause::sign(&word, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(bed.b_hears("pauses").1, format!("{HOST} {NOW}\n"));
    assert_eq!(bed.b_hears(&format!("pause {HOST}")).0, OK);
    let digest = bed.digest(HOST, 1);
    for words in all_words() {
        assert_eq!(bed.gives(&link(9), &words), (NONE, String::new()), "{words}");
    }
    assert_eq!((bed.file(&link(9), &digest), bed.file(&link_of(&bed.b), &digest)), ([NONE; 3], ["sheet", "all", "piece"]));
}

#[test]
fn a_question_with_other_words_is_odd_and_names_no_path() {
    let bed = Bed::confirmed();
    for words in ["", "other", "live now then", "site ../x", "release/../x", "access ../../control", &format!("site {HOST} more"), &format!("file {HOST}"), &format!("file {HOST} x"), &format!("file {HOST} -1"), &format!("file {HOST} 1 1"), &format!("build {HOST} ab"), &format!("build {HOST} ../../x")] {
        assert_eq!(bed.b_hears(words), (ODD, String::new()), "{words:?}");
    }
    assert!(bed.on_the_shelf().is_empty());
}

#[test]
fn only_the_version_that_is_live_is_given_with_the_size_of_its_file() {
    let bed = Bed::confirmed();
    let size = fs::metadata(bed.signed_file(HOST)).unwrap().len();
    assert_eq!(bed.b_hears(&format!("file {HOST} 1")), (OK, format!("{} {size}", bed.digest(HOST, 1))));
    assert_eq!(bed.b_hears(&format!("file {HOST} 2")).0, NONE);
    let old = bed.digest(HOST, 1);
    deploy(&bed.dir, &bed.a, &bed.keys, 2, b"<h1>two</h1>");
    assert_eq!((bed.b_hears(&format!("file {HOST} 1")).0, bed.file(&link_of(&bed.b), &old)), (NONE, [NONE; 3]), "the one before it stays here");
    assert_ne!(bed.digest(HOST, 2), old);
}

/// `b` has the digest and is in the middle of the file. The owner closes the site, opens it again and takes it from the network: the next piece goes by that, and a
/// server that knows the digest hears no more than one that made it up.
#[test]
fn each_piece_of_a_file_goes_by_what_the_owner_says_at_that_moment() {
    let bed = Bed::confirmed();
    let (b, digest) = (link_of(&bed.b), bed.digest(HOST, 1));
    let all = ["sheet", "all", "piece"];
    assert_eq!(bed.file(&b, &digest), all);
    bed.says(|site| (site.closed, site.issued) = (true, NOW + 1));
    assert_eq!((bed.file(&b, &digest), bed.b_hears(&format!("file {HOST} 1")).0), ([NONE; 3], NONE));
    assert_eq!(bed.file(&b, &"ab".repeat(48)), [NONE; 3]);
    bed.says(|site| site.issued = NOW + 2);
    assert_eq!(bed.file(&b, &digest), all);
    bed.says(|site| (site.gone, site.issued) = (true, NOW + 3));
    assert_eq!(bed.file(&b, &digest), [NONE; 3]);
}

#[test]
fn a_server_that_is_taken_off_the_list_does_not_get_the_rest_of_a_file() {
    let bed = Bed::confirmed();
    let (b, digest) = (link_of(&bed.b), bed.digest(HOST, 1));
    assert_eq!(bed.file(&b, &digest), ["sheet", "all", "piece"]);
    let mut list = serverlist::mine(bed.a.root()).unwrap().unwrap();
    list.serial += 1;
    list.members.retain(|member| member.name == "a");
    let _taken = bed.joined.net.kept().offer(&signed_list(&list, &bed.owner)).unwrap();
    assert_eq!((bed.file(&b, &digest), bed.b_hears("live").0), ([NONE; 3], NONE));
}

/// The file of a version was damaged and put there again: whoever still has the digest from before gets no byte of another file for it.
#[test]
fn a_file_that_changes_gets_another_digest_and_the_one_before_it_is_no_file_any_more() {
    let bed = Bed::confirmed();
    let (b, old) = (link_of(&bed.b), bed.digest(HOST, 1));
    let path = bed.signed_file(HOST);
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"another file").unwrap();
    assert_eq!(bed.file(&b, &old)[2], UNREAD);
    let new = bed.digest(HOST, 1);
    assert_ne!(new, old);
    assert_eq!((bed.file(&b, &old), bed.file(&b, &new)), ([NONE; 3], ["sheet", "all", "piece"]));
    assert_eq!(bed.on_the_shelf().len(), 1);
}

/// The owner has one signed file on two names. When it goes from the one, the other one still gives it.
#[test]
fn a_file_of_two_sites_is_given_for_the_one_that_stays() {
    const TWIN: &str = "twin.example.org";
    let bed = Bed::confirmed();
    let b = link_of(&bed.b);
    let (site, twin) = (bed.a.site(HOST).unwrap(), bed.a.ensure_site(TWIN).unwrap());
    let name = site.versions()[0].clone();
    fs::create_dir_all(twin.versions_dir().join(&name)).unwrap();
    fs::copy(bed.signed_file(HOST), twin.versions_dir().join(&name).join(crate::store::SIGNED_FILE)).unwrap();
    twin.set_current(&name).unwrap();
    bed.says(|site| site.host = TWIN.to_string());
    let digest = bed.digest(HOST, 1);
    assert_eq!((bed.digest(TWIN, 1), bed.on_the_shelf().len()), (digest.clone(), 1));
    fs::remove_file(bed.signed_file(TWIN)).unwrap();
    assert_eq!((bed.digest(HOST, 1), bed.file(&b, &digest)), (digest.clone(), ["sheet", "all", "piece"]));
}

/// A server that names one version after the other fills no memory: the file that was asked for the longest ago gives way, and one that is asked for again does not.
#[test]
fn as_many_files_as_the_cap_says_are_given_and_the_one_that_was_asked_for_last_stays() {
    let bed = Bed::confirmed();
    let lay = |number: usize| {
        let path = bed.dir.path().join(format!("file-{number}"));
        if !path.exists() {
            fs::write(&path, number.to_string()).unwrap();
        }
        bed.joined.shares.lay(&bed.joined.net, HOST, What::Version(number as u64), &path).unwrap().0
    };
    let first: Vec<Digest> = (0..MOST_GIVEN).map(lay).collect();
    assert_eq!(bed.on_the_shelf().len(), MOST_GIVEN);
    assert_eq!(lay(0), first[0]);
    let last = lay(MOST_GIVEN);
    let there = bed.on_the_shelf();
    assert_eq!((there.len(), there.contains(&first[0]), there.contains(&first[1]), there.contains(&last)), (MOST_GIVEN, true, false, true));
}
