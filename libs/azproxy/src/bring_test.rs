use super::*;
use crate::sitelist::{CertificateInfo, PreviewInfo, ProxySites, VersionRef};

/// A link whose publisher has the key 00...00.
const LINK: &str = "https://drive.example.org/l/abcdefghijkl#pk=0000000000000000000000000000000000000000000000000000000000000000";

fn root(byte: char) -> String {
    std::iter::repeat_n(byte, 64).collect()
}

fn site(host: &str, live: Option<(u64, char)>, follows: Option<&str>, mode: &str, acme: bool) -> SiteInfo {
    SiteInfo {
        host: host.to_string(),
        mode: mode.to_string(),
        live: live.map(|(version, byte)| VersionRef { version, root: root(byte) }),
        staged: Vec::new(),
        older: Vec::new(), highest: 0, with_setup: Vec::new(),
        rollout: None,
        previews: PreviewInfo::default(),
        bytes: 0,
        changed: 0,
        follows: follows.map(str::to_string),
        certificate: Some(CertificateInfo { state: "serving".to_string(), days_left: 80, ended: false, renewal: acme.then(|| "renews by itself".to_string()), failing: false, shares: None }),
        problem: None,
        publisher: None,
        approval: None,
        pinned: false,
        paused: None,
        memory_index_bytes: 0,
        memory_body_bytes: 0,
        app_cache_bytes: 0, services: crate::service_state::Services::default(),
        monitor: Default::default(),
    }
}

fn listing(rows: Vec<(&str, Result<Vec<SiteInfo>, String>)>) -> Listing {
    Listing { proxies: rows.into_iter().map(|(name, sites)| ProxySites { proxy: name.to_string(), address: format!("{name}.example.org"), sites, memory: None, peers: None, disk: None, before: Ok(Vec::new()) }).collect() }
}

fn kept(host: &str) -> Option<(PathBuf, String)> {
    match host {
        "files.test" => Some((PathBuf::from("/b/files.test.sdt"), root('a'))),
        "old.test" => Some((PathBuf::from("/b/old.test.sdt"), root('0'))),
        _ => None,
    }
}

#[test]
fn a_new_server_follows_links_gets_the_live_build_and_is_told_what_is_left_out() {
    let picture = listing(vec![
        ("fra1", Ok(vec![site("link.test", Some((3, 'c')), Some(LINK), "auto", false), site("files.test", Some((7, 'a')), None, "staged", true), site("old.test", Some((2, 'b')), None, "auto", false), site("none.test", Some((1, 'd')), None, "auto", false)])),
        ("sfo1", Err("did not answer".to_string())),
        ("new1", Ok(Vec::new())),
    ]);
    let steps = plan(&picture, "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert_eq!(steps[0], Step::Follow { host: "link.test".to_string(), link: LINK.to_string(), from: "fra1".to_string() });
    // sfo1 may have a database address for it, so the new server is not told that the site lives: it would begin with an empty file.
    assert_eq!(steps[1], Step::Push { host: "files.test".to_string(), file: PathBuf::from("/b/files.test.sdt"), version: 7, from: "fra1".to_string(), staged: true, acme: true, shares: None, put: Put::AsSet });
    assert_eq!(steps[2], Step::Skip { host: "old.test".to_string(), why: Skipped::OtherBuild { from: "fra1".to_string(), version: 2 } });
    let Step::Skip { why, .. } = &steps[2] else { panic!("{steps:?}") };
    assert_eq!(why.words("old.test", "main"), "version 2 is live on fra1, and the build of it is not on this computer: azproxy deploy FOLDER --site old.test --network main");
    assert_eq!(steps[3], Step::Skip { host: "none.test".to_string(), why: Skipped::NoBuild { from: "fra1".to_string(), version: 1 } });
    assert_eq!(steps.len(), 4);
    // sfo1 may have a site that nobody else has
    assert_eq!(unread(&picture, "new1"), vec![("sfo1".to_string(), "did not answer".to_string())]);
}

/// The first server is asked first and says that every version goes live at once. The second one still holds them back.
#[test]
fn one_server_that_holds_versions_back_is_enough_for_the_new_one() {
    let row = |mode: &str| Ok(vec![site("files.test", Some((7, 'a')), None, mode, false)]);
    for (first, second, wanted) in [("auto", "staged", true), ("staged", "auto", true), ("auto", "auto", false)] {
        let steps = plan(&listing(vec![("fra1", row(first)), ("sfo1", row(second)), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
        assert!(matches!(steps[..], [Step::Push { staged, .. }] if staged == wanted), "{first}, {second}: {steps:?}");
    }
}

#[test]
fn a_second_run_finds_the_site_in_place_and_a_site_with_nothing_live_is_named_once() {
    let picture = listing(vec![
        ("fra1", Ok(vec![site("files.test", Some((7, 'a')), None, "auto", false), site("wait.test", None, None, "staged", false)])),
        ("sfo1", Ok(vec![site("wait.test", None, None, "staged", false)])),
        ("new1", Ok(vec![site("files.test", Some((7, 'a')), None, "auto", false)])),
    ]);
    let steps = plan(&picture, "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert_eq!(steps, vec![Step::Have { host: "files.test".to_string(), version: 7, acme: None }, Step::Skip { host: "wait.test".to_string(), why: Skipped::NowhereLive }]);
}

/// The owner adds a server because more visitors come. One of the old servers was taken over and says that a site follows a link with a page of the
/// attacker. The new server would show that page under the right name and with a valid certificate.
#[test]
fn a_link_that_a_server_names_is_followed_only_when_its_publisher_is_the_owner_or_one_that_he_approved() {
    let (own, agency, stranger) = ([0; 32], [7; 32], [0xee; 32]);
    let approved = crate::records::ApprovedBuild { publisher: agency, root: [1; 32], later: true };
    let ours = |host: &str, key: &[u8; 32]| crate::approval::is_ours(key, Some(&own), Some(&approved).filter(|_| host == "agency.test"));
    let step = |host: &str, link: &str| {
        let rows = vec![("fra1", Ok(vec![site(host, Some((3, 'c')), Some(link), "auto", true)])), ("new1", Ok(Vec::new()))];
        plan(&listing(rows), "new1", &kept, &|_| None, &ours, &|_| true).remove(0)
    };
    let of = |key: &[u8; 32]| format!("https://drive.example.org/l/abcdefghijkl#pk={}", azlin_sdt::text::hex(key));
    assert!(matches!(step("shop.test", &of(&own)), Step::Follow { .. }));
    assert!(matches!(step("agency.test", &of(&agency)), Step::Follow { .. }));
    // An approval counts for its own site, and no build that is kept here goes in place of the page.
    for (host, key) in [("shop.test", stranger), ("agency.test", stranger), ("shop.test", agency), ("files.test", stranger)] {
        let left = step(host, &of(&key));
        assert_eq!(left, Step::Skip { host: host.to_string(), why: Skipped::ForeignLink { from: "fra1".to_string(), publisher: Some(key) } });
        assert_eq!(left.certificate(), None);
    }
    // A link without a key, one that is damaged, and the word of a server that follows a link and does not name it.
    for link in ["https://drive.example.org/l/abcdefghijkl", "HTTPS://drive.example.org/l/abcdefghijkl#pk=00", "ftp://x/l/abcdefghijkl", ""] {
        assert_eq!(step("shop.test", link), Step::Skip { host: "shop.test".to_string(), why: Skipped::ForeignLink { from: "fra1".to_string(), publisher: None } }, "{link}");
    }
    let why = Skipped::ForeignLink { from: "fra1".to_string(), publisher: Some(stranger) };
    assert_eq!(why.end(), End::NotDone);
    assert_eq!(why.words("shop.test", "main"), "fra1 follows a public link of publisher eeeeeeeeeeeeeeee, which is not your key and which you did not approve for shop.test. With the link that you know to be right: azproxy follow LINK --site shop.test --network main");
}

#[test]
fn a_drive_place_is_not_followed_by_hand() {
    let picture = listing(vec![("fra1", Ok(vec![site("d.test", Some((1, 'a')), Some("bucket s3.example.org pages"), "auto", false)])), ("new1", Ok(Vec::new()))]);
    let steps = plan(&picture, "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert!(matches!(&steps[0], Step::Skip { why: Skipped::PlaceOfDrive { .. }, .. }), "{steps:?}");
}

#[test]
fn the_second_host_of_a_site_has_the_build_that_is_kept_under_the_first() {
    let build = |kept_for: &str| {
        let named: &[&str] = match kept_for {
            "example.org" => &["example.org", "WWW.example.org"],
            "other.org" => &["other.org"],
            _ => return None,
        };
        Some(Build { file: format!("{kept_for}.sdt").into(), root: format!("root of {kept_for}"), hosts: named.iter().map(|host| (*host).to_string()).collect() })
    };
    let hosts = ["other.org", "example.org", "www.example.org", "alone.org"].map(str::to_string);
    let kept = |host: &str| build_for(host, &hosts, &build).map(|(file, _)| file.display().to_string());
    assert_eq!(kept("www.example.org").as_deref(), Some("example.org.sdt"));
    assert_eq!(kept("other.org").as_deref(), Some("other.org.sdt"));
    assert_eq!(kept("alone.org"), None);
}

#[test]
fn a_site_that_has_the_certificate_of_another_one_is_not_put_on_acme_and_one_that_lacks_its_own_is_named() {
    let with = |host: &str, shares: Option<&str>, renewal: &str| {
        let mut row = site(host, Some((7, 'a')), None, "auto", true);
        row.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 80, ended: false, renewal: Some(renewal.to_string()), failing: false, shares: shares.map(str::to_string) });
        row
    };
    let kept = |host: &str| Some((PathBuf::from(format!("/b/{host}")), root('a')));
    let here = vec![with("shop.test", Some("www.test"), "comes with www.test"), with("www.test", None, "renews by itself")];
    let steps = plan(&listing(vec![("fra1", Ok(here.clone())), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    let orders: Vec<(&str, bool, Option<&str>)> = steps.iter().map(|step| match step { Step::Push { host, acme, shares, .. } => (host.as_str(), *acme, shares.as_deref()), other => panic!("{other:?}") }).collect();
    assert_eq!(orders, [("shop.test", false, Some("www.test")), ("www.test", true, None)]);
    assert_eq!(steps.iter().filter_map(Step::certificate).collect::<Vec<_>>(), [("www.test".to_string(), "fra1".to_string())]);
    // A second run after one that brought the files and not the certificate.
    let mut lacks = with("www.test", None, "asking for the first certificate");
    lacks.certificate.as_mut().unwrap().state = "self-signed".to_string();
    let steps = plan(&listing(vec![("fra1", Ok(vec![here[1].clone()])), ("new1", Ok(vec![lacks]))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert_eq!(steps, [Step::Have { host: "www.test".to_string(), version: 7, acme: Some("fra1".to_string()) }]);
    assert_eq!(steps[0].certificate(), Some(("www.test".to_string(), "fra1".to_string())));
    let steps = plan(&listing(vec![("fra1", Ok(vec![here[1].clone()])), ("new1", Ok(vec![here[1].clone()]))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert_eq!(steps, [Step::Have { host: "www.test".to_string(), version: 7, acme: None }]);
    assert_eq!(steps[0].certificate(), None);
}

#[test]
fn a_certificate_is_ordered_for_the_network_when_every_server_with_the_site_renews_it_and_not_on_the_word_of_one() {
    let renews = |acme| vec![site("bank.test", Some((7, 'a')), None, "auto", acme)];
    let mut shared = renews(true);
    shared[0].certificate.as_mut().unwrap().shares = Some("www.test".to_string());
    // web2 was broken into and says that it renews a certificate for a site that has one of a person on web1.
    let doubts = |rows: Vec<(&str, Result<Vec<SiteInfo>, String>)>| without_authority(&listing(rows), "new1", "bank.test");
    assert_eq!(doubts(vec![("web2", Ok(renews(true))), ("web1", Ok(renews(false))), ("new1", Ok(Vec::new()))]), ["web1"]);
    assert_eq!(doubts(vec![("web2", Ok(renews(true))), ("web1", Ok(shared))]), ["web1"], "it has the certificate of another site there");
    assert_eq!(doubts(vec![("web2", Ok(renews(true))), ("web1", Err("did not answer".to_string()))]), ["web1"], "nobody knows what it has");
    assert!(doubts(vec![("web2", Ok(renews(true))), ("web1", Ok(renews(true))), ("web3", Ok(Vec::new())), ("new1", Ok(renews(false)))]).is_empty());
}

#[test]
fn a_step_orders_a_certificate_only_when_the_other_servers_say_the_same() {
    let step = Step::Have { host: "bank.test".to_string(), version: 7, acme: Some("web2".to_string()) };
    let with = |acme| Ok(vec![site("bank.test", Some((7, 'a')), None, "auto", acme)]);
    let asked = |other: bool| certificate_of(&step, &listing(vec![("web2", with(true)), ("web1", with(other)), ("new1", Ok(Vec::new()))]), "new1");
    let (host, from) = ("bank.test".to_string(), "web2".to_string());
    assert_eq!(asked(true), Certificate::Order { host: host.clone(), from: from.clone() });
    assert_eq!(asked(false), Certificate::Ask { host, from, others: vec!["web1".to_string()] });
    assert_eq!(certificate_of(&Step::Have { host: "bank.test".to_string(), version: 7, acme: None }, &listing(Vec::new()), "new1"), Certificate::Nothing);
}

#[test]
fn a_site_with_an_approval_is_brought_only_with_the_one_of_this_computer() {
    let word = format!("{} {} single", root('1'), root('a'));
    let approved = |approval: Option<&str>| SiteInfo { approval: approval.map(str::to_string), ..site("link.test", Some((3, 'c')), Some(LINK), "auto", false) };
    let step = |held: Option<&str>, ours: Option<&str>| plan(&listing(vec![("fra1", Ok(vec![approved(held)])), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| ours.map(str::to_string), &|_, _| true, &|_| false).remove(0);
    assert!(matches!(step(Some(&word), Some(&word)), Step::Follow { .. }));
    // a server that names another approval, or none, does not get its word signed
    let other = word.replace("single", "later");
    for (held, ours) in [(Some(word.as_str()), None), (Some(other.as_str()), Some(word.as_str())), (None, Some(word.as_str())), (Some("damaged"), Some(word.as_str()))] {
        assert!(matches!(step(held, ours), Step::Skip { why: Skipped::Approval { .. }, .. }), "{held:?} {ours:?}");
    }
    // the first server missed the record, the second one holds it
    let two = |ours: Option<&str>| plan(&listing(vec![("fra1", Ok(vec![approved(None)])), ("sfo1", Ok(vec![approved(Some(&word))])), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| ours.map(str::to_string), &|_, _| true, &|_| false).remove(0);
    assert!(matches!(two(None), Step::Skip { why: Skipped::Approval { other }, .. } if other == "sfo1"));
    assert!(matches!(two(Some(&word)), Step::Follow { .. }));
}

#[test]
fn one_run_names_the_sites_that_are_too_many_and_the_next_run_brings_them() {
    let name = |nr: usize| format!("s{nr:03}.test");
    let follows = |nr: usize| site(&name(nr), Some((1, 'c')), Some(LINK), "auto", false);
    let all: Vec<SiteInfo> = (0..MOST_SITES + 6).map(follows).collect();
    let left = |there: Vec<SiteInfo>| plan(&listing(vec![("fra1", Ok(all.clone())), ("new1", Ok(there))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false).into_iter().filter(|step| matches!(step, Step::Skip { why: Skipped::TooMany, .. })).count();
    assert_eq!(left(Vec::new()), 6);
    assert_eq!(left((0..MOST_SITES).map(follows).collect()), 0);
}

/// A site with a database address: the new server does not have it, and would begin with an empty file.
#[test]
fn a_site_with_a_database_address_is_not_told_to_be_live_elsewhere() {
    let mut there = site("files.test", Some((7, 'a')), None, "staged", false);
    there.services.relay = Some(crate::service_state::ServiceState::new(1, crate::service_state::Word::Ready, 0, "mysql"));
    let on_a_file = site("files.test", Some((7, 'a')), None, "staged", false);
    // Also when the server that is asked first still has a file.
    for before in [vec![there.clone()], vec![on_a_file, there]] {
        let rows = before.into_iter().zip(["fra1", "fra2"]).map(|(site, name)| (name, Ok(vec![site]))).chain([("new1", Ok(Vec::new()))]);
        let steps = plan(&listing(rows.collect()), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
        assert!(matches!(&steps[..], [Step::Push { put: Put::AsSet, .. }]), "{steps:?}");
    }
    // No server has one, and every one said so: the site lives on its file, and goes on at the new server with it.
    let on_a_file = site("files.test", Some((7, 'a')), None, "staged", false);
    let steps = plan(&listing(vec![("fra1", Ok(vec![on_a_file])), ("fra2", Ok(Vec::new())), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert!(matches!(&steps[..], [Step::Push { put: Put::Known, .. }]), "{steps:?}");
    // One that does not answer may have it.
    let on_a_file = site("files.test", Some((7, 'a')), None, "staged", false);
    let steps = plan(&listing(vec![("fra1", Ok(vec![on_a_file])), ("fra2", Err("no answer".to_string())), ("new1", Ok(Vec::new()))]), "new1", &kept, &|_| None, &|_, _| true, &|_| false);
    assert!(matches!(&steps[..], [Step::Push { put: Put::AsSet, .. }]), "{steps:?}");
}

/// The version that is live was put there from another computer: this one has no build of it.
#[test]
fn a_site_that_the_others_tell_is_taken_from_them_when_this_computer_has_no_build_of_it() {
    let row = site("a.test", Some((7, 'a')), None, "staged", false);
    let picture = listing(vec![("fra1", Ok(vec![row])), ("new1", Ok(Vec::new()))]);
    for (kept, knows) in [(None, true), (Some(("/builds/a.sdt".into(), "cd".repeat(32))), true), (None, false)] {
        let steps = plan(&picture, "new1", &|_| kept.clone(), &|_| None, &|_, _| true, &|_| knows);
        if knows {
            assert_eq!(steps, vec![Step::Wait { host: "a.test".to_string(), version: 7, from: "fra1".to_string(), acme: false, address: Address::Nowhere }]);
        } else {
            assert!(matches!(&steps[0], Step::Skip { why: Skipped::NoBuild { .. }, .. }), "{steps:?}");
        }
    }
}
