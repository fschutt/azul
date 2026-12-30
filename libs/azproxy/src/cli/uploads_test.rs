//! The question of a deploy about what a server has from the network before.

use super::*;
use crate::{
    fixtures::HOST,
    sitelist::{list_root, tests::info, ProxySites},
    store::rooms::RoomName,
    takeover::tests::moved,
};

const NOW: u64 = 1_800_000_000;
static AGAIN: &str = "azproxy deploy shop --site site.example.org --network side";

fn former(from: u8, files: bool, keys: &[&str]) -> Former {
    Former { host: HOST.to_string(), from: RoomName::parse(&format!("{}.1", format!("{from:02x}").repeat(16))).unwrap(), answers: true, shut: None, waits: None, files, keys: keys.iter().map(ToString::to_string).collect(), runs: files, asks: true, mail: false, over: false }
}

fn server(name: &str, live: bool, before: Result<Vec<Former>, String>) -> ProxySites {
    ProxySites { proxy: name.to_string(), address: String::new(), sites: Ok(if live { vec![info(HOST, Some(3))] } else { Vec::new() }), memory: None, peers: None, disk: None, before }
}

fn silent(name: &str) -> ProxySites {
    ProxySites { sites: Err("no answer".to_string()), ..server(name, false, Err("no answer".to_string())) }
}

fn says(answer: Answer) -> Said {
    Said { answer: Some(answer), ..Said::default() }
}

/// The decision, the questions that were asked, and what stands on the error output.
fn decided(proxies: Vec<ProxySites>, said: &Said, noted: &[&str], person: &mut dyn FnMut(&str) -> bool) -> (Result<Option<Word>, Failure>, Vec<String>, String) {
    decided_for(App::TakesNothing, proxies, said, noted, person)
}

fn decided_for(app: App, proxies: Vec<ProxySites>, said: &Said, noted: &[&str], person: &mut dyn FnMut(&str) -> bool) -> (Result<Option<Word>, Failure>, Vec<String>, String) {
    let (mut asked, mut err) = (Vec::new(), Vec::new());
    let noted: Vec<String> = noted.iter().map(ToString::to_string).collect();
    let word = decide(&Question { listing: &Listing { proxies }, host: HOST, said, noted: &noted, app, again: AGAIN }, &mut |question| { asked.push(question.to_string()); person(question) }, &mut err);
    (word, asked, String::from_utf8(err).unwrap())
}

fn word(chosen: Chosen, waiting: &[&str]) -> Option<Word> {
    Some(Word { chosen, waiting: waiting.iter().map(ToString::to_string).collect() })
}

/// RED when a deploy without a terminal chooses by itself: either the uploads of the visitors are gone, or a secret goes on that somebody wanted to change.
#[test]
fn without_an_answer_the_deploy_stops_and_names_both_commands() {
    let servers = || vec![server("web1", false, Ok(vec![former(1, true, &["APP_KEY"])])), server("web2", false, Ok(Vec::new()))];
    let (failure, asked, _) = decided(servers(), &Said::default(), &[], &mut |_| false);
    let failure = failure.unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit, asked.len()), ("uploads-ask", exit::REFUSED, 2));
    assert!(failure.message.contains("web1: files of its visitors and the secret APP_KEY of its app\n"), "{}", failure.message);
    for flag in ["--from-before", "--empty"] {
        assert!(failure.message.contains(&format!("\n  {AGAIN} {flag}")), "{}", failure.message);
    }
    let (first, asked, _) = decided(servers(), &Said::default(), &[], &mut |_| true);
    assert_eq!((first.unwrap(), asked.len()), (word(Chosen::FromBefore("web1".to_string()), &["web1"]), 1));
    let mut turn = 0;
    let (second, ..) = decided(servers(), &Said::default(), &[], &mut |_| { turn += 1; turn == 2 });
    assert_eq!(second.unwrap(), word(Chosen::Empty, &["web1"]));
    let (none, asked, err) = decided(vec![server("web1", true, Ok(Vec::new()))], &Said::default(), &[], &mut |_| panic!("nothing is to be asked"));
    assert_eq!((none.unwrap(), asked.len(), err.as_str()), (None, 0, ""));
}

#[test]
fn the_files_come_from_the_server_that_ran_the_app() {
    let of = |proxies: Vec<ProxySites>, server: Option<&str>| decided(proxies, &Said { server: server.map(str::to_string), ..says(Answer::FromBefore) }, &[], &mut |_| panic!("it is said")).0.map(|word| word.unwrap().chosen);
    let idle = Former { runs: false, ..former(1, true, &["APP_KEY"]) };
    let servers = || vec![server("a", false, Ok(vec![former(1, false, &["APP_KEY"])])), server("b", false, Ok(vec![idle.clone()])), server("c", false, Ok(vec![former(1, true, &["APP_KEY"])]))];
    assert_eq!(of(servers(), None).unwrap(), Chosen::FromBefore("c".to_string()));
    assert_eq!(of(servers(), Some("b")).unwrap(), Chosen::FromBefore("b".to_string()));
    assert_eq!(of(servers(), Some("d")).unwrap_err().exit, 64);
    let two = |second: u8, files: bool| vec![server("a", false, Ok(vec![former(1, files, &["K"])])), server("b", false, Ok(vec![former(second, files, &["K"])]))];
    assert_eq!(of(two(1, true), None).unwrap_err().code, "which-files");
    assert_eq!(of(two(1, false), None).unwrap(), Chosen::FromBefore("a".to_string()), "the servers of one network had the same secrets");
    assert_eq!(of(two(2, false), None).unwrap_err().code, "which-files", "two networks");
}

/// The network has the site already, and a server with an old copy came into it.
#[test]
fn a_site_that_is_live_takes_nothing_over() {
    let servers = || vec![server("web1", true, Ok(Vec::new())), server("web2", false, Ok(vec![former(1, true, &[])]))];
    assert_eq!(decided(servers(), &says(Answer::FromBefore), &[], &mut |_| true).0.unwrap_err().code, "has-its-own-files");
    let (stopped, asked, _) = decided(servers(), &Said::default(), &[], &mut |_| false);
    let message = stopped.unwrap_err().message;
    assert!(asked.len() == 1 && message.contains("--empty") && !message.contains("--from-before"), "{asked:?} {message}");
    assert_eq!(decided(servers(), &says(Answer::Empty), &[], &mut |_| false).0.unwrap(), word(Chosen::Empty, &["web2"]));
}

/// RED when the first version goes to the others while the server with the uploads is off: their app starts with a new key.
#[test]
fn a_server_that_is_off_and_is_known_to_have_files_stops_a_first_version() {
    let servers = || vec![server("web1", false, Ok(Vec::new())), silent("web2")];
    for said in [Said::default(), says(Answer::FromBefore)] {
        let failure = decided(servers(), &said, &["web2"], &mut |_| true).0.unwrap_err();
        assert!(failure.exit == exit::TRY_LATER && failure.message.contains("web2 does not answer") && failure.message.contains(&format!("{AGAIN} --without web2")), "{}", failure.message);
    }
    // The word goes into the signed text, so that the old copy of web2 stays closed when web2 is there again.
    assert_eq!(decided(servers(), &says(Answer::Empty), &["web2"], &mut |_| true).0.unwrap(), word(Chosen::Empty, &[]));
    let (word, _, err) = decided(servers(), &Said::default(), &[], &mut |_| true);
    assert!(word.unwrap().is_none() && err.contains("web2 was not asked"), "{err}");
    let (word, _, err) = decided(vec![server("web1", true, Ok(Vec::new())), silent("web2")], &Said::default(), &["web2"], &mut |_| true);
    assert_eq!((word.unwrap(), err.as_str()), (None, ""), "a new version of a site that is there does not wait for it");
}

/// Another computer moved the server, so this one has no note about it. RED when an app that keeps files begins on the others all the same.
#[test]
fn a_server_that_is_off_stops_the_first_version_of_an_app_until_the_owner_goes_on_without_it() {
    let servers = || vec![server("web1", false, Ok(Vec::new())), silent("web2")];
    for app in [App::MayTake, App::NotKnown] {
        let failure = decided_for(app, servers(), &Said::default(), &[], &mut |_| true).0.unwrap_err();
        assert!(failure.exit == exit::TRY_LATER && failure.message.contains("may have files that visitors"), "{}", failure.message);
    }
    let without = |names: &[&str]| Said { without: names.iter().map(ToString::to_string).collect(), ..Said::default() };
    assert_eq!(decided_for(App::MayTake, servers(), &without(&["web2"]), &["web2"], &mut |_| true).0.unwrap(), word(Chosen::Empty, &[]));
    for (name, says) in [("web1", "that server answers"), ("web9", "none of the servers")] {
        let failure = decided_for(App::MayTake, servers(), &without(&[name]), &[], &mut |_| true).0.unwrap_err();
        assert!(failure.exit == exit::USAGE && failure.message.contains(says), "{}", failure.message);
    }
    // What a server that answers has is asked about all the same.
    let with_files = || vec![server("web1", false, Ok(vec![former(1, true, &[])])), silent("web2")];
    assert_eq!(decided_for(App::MayTake, with_files(), &Said { without: vec!["web2".to_string()], ..says(Answer::FromBefore) }, &[], &mut |_| false).0.unwrap(), word(Chosen::FromBefore("web1".to_string()), &["web1"]));
    assert_eq!(decided_for(App::MayTake, with_files(), &says(Answer::FromBefore), &[], &mut |_| false).0.unwrap_err().exit, exit::TRY_LATER);
    let nobody = decided_for(App::MayTake, vec![server("web1", false, Ok(Vec::new()))], &says(Answer::FromBefore), &[], &mut |_| false).0.unwrap_err();
    assert_eq!(nobody.code, "nothing-from-before", "the person thinks that something comes over");
    let known = who_knows(&Listing { proxies: servers() }, HOST, &word(Chosen::Empty, &[]).unwrap());
    assert!(known.contains("what web2 may have"), "{known}");
}

/// RED when a server that did not hear the answer is left waiting because another one took it.
#[cfg(feature = "install")]
#[test]
fn the_answer_that_was_signed_goes_to_the_servers_that_still_wait() {
    use netsite::Start as Signed;
    let listing = Listing { proxies: vec![server("web1", true, Ok(Vec::new())), server("web2", false, Ok(vec![former(1, true, &[])]))] };
    let again = |signed: &Signed, said: &Said| once_more(&listing, HOST, "side", signed, said);
    assert_eq!(again(&Signed::Empty, &Said::default()).unwrap(), word(Chosen::AsSigned(Signed::Empty), &["web2"]));
    assert_eq!(again(&Signed::Empty, &says(Answer::FromBefore)).unwrap_err().code, "said-in-the-network");
    assert_eq!(again(&Signed::FromBefore("00".repeat(16)), &says(Answer::Empty)).unwrap_err().code, "said-in-the-network");
    let nobody = Listing { proxies: vec![server("web1", true, Ok(Vec::new()))] };
    assert_eq!(once_more(&nobody, HOST, "side", &Signed::Empty, &Said::default()).unwrap(), None);
}

fn env() -> Env {
    crate::cli::tests::env(&azul_storage::testing::TempDir::new("azproxy-uploads"))
}

/// The answer on the server itself.
#[test]
fn the_answer_is_written_down_once_and_ends_the_question() {
    let (bed, now) = moved();
    assert!(note(&now, &env(), "other.example.org", Answer::Empty).is_err());
    assert!(note(&now, &env(), HOST, Answer::FromBefore).unwrap().contains("takes over"));
    assert_eq!(served::start_of(&now, HOST).unwrap(), Some(Start::FromBefore));
    assert!(!list_root(&now, NOW, Some(HOST)).unwrap().formers()[0].1.asks);
    served::note_start(&now, HOST, Start::Copying).unwrap();
    assert_eq!(note(&now, &env(), HOST, Answer::Empty).unwrap_err().code, "copy-under-way");
    served::note_start(&now, HOST, Start::NotCopied).unwrap();
    assert!(note(&now, &env(), HOST, Answer::Empty).is_ok());
    assert_eq!(bed.shown(), Some((1, false)), "the new site begins without them");
}

/// RED when `--from-before` takes the site of now away too, or leaves a certificate or a password in the folder from before.
#[test]
fn only_the_copies_from_before_go_and_their_app_files_stay() {
    let (bed, now) = moved();
    let before = bed.old();
    let password = before.site().proxy().secrets_dir().join(HOST).join("DB_PASSWORD");
    std::fs::write(&password, "x").unwrap();
    let bundle = before.site().bundle_file();
    std::fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    std::fs::write(&bundle, "pem").unwrap();
    let kept = crate::control::remove_from_before(&now, None, NOW).unwrap();
    assert!(matches!(kept.as_slice(), [one] if one.contains("stays: the site still shows its certificate")) && bundle.is_file() && bed.shown() == Some((7, true)), "{kept:?}");
    let own = now.site(HOST).unwrap().bundle_file();
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::write(&own, "pem").unwrap();
    let gone = crate::control::remove_from_before(&now, None, NOW).unwrap();
    assert!(matches!(gone.as_slice(), [one] if one.contains(HOST) && one.contains(".removed")), "{gone:?}");
    assert!(!before.site().root().exists() && !password.exists() && own.is_file());
    assert!(before.site().proxy().secrets_dir().join(HOST).join("APP_KEY").exists(), "without it nobody reads what the app encrypted");
    assert!(now.site(HOST).unwrap().root().is_dir());
    assert_eq!((bed.shown(), crate::control::remove_from_before(&now, None, NOW).unwrap().len()), (Some((1, false)), 0));
}
