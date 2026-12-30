use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{service_state::ServiceState, sitelist::{ProxySites, SiteInfo}};

const HOST: &str = "shop.example.org";

#[test]
fn a_made_password_is_long_plain_and_never_the_same() {
    let (one, two) = (make_password(&mut OsRng).unwrap(), make_password(&mut OsRng).unwrap());
    assert_eq!(one.len(), MADE);
    assert!(one.bytes().all(|byte| LETTERS.contains(&byte)));
    assert_ne!(*one, *two);
    check_password(&one).unwrap();
}

#[test]
fn a_password_that_is_refused_is_not_in_the_words() {
    for bad in ["short", " starts-with-a-space", "has-a-line\nbreak-in-it", &"x".repeat(201)] {
        let failure = check_password(bad).unwrap_err();
        assert!(!failure.message.contains(bad.trim()), "{}", failure.message);
    }
}

#[test]
fn the_file_holds_values_and_no_password() {
    let (values, outside) = read_values(br#"{"title":"Mein Laden","plugins":["a/a.php","b.php"],"public":false,"database":"outside"}"#, None).unwrap();
    assert!(outside);
    let get = |name: &str| values.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str());
    assert_eq!((get("title"), get("plugins"), get("public"), get("database")), (Some("Mein Laden"), Some("a/a.php,b.php"), Some("0"), None));
    let (title, admin) = ("title".to_string(), "admin".to_string());
    let step = Setup { command: vec!["php".to_string()], timeout_seconds: 60, values: vec![title.clone()], secrets: vec![PASSWORD.to_string()] };
    check_values(br#"{"title":"Mein Laden","database":"outside"}"#, &step).unwrap();
    for (text, bad) in [
        (r#"{"password":"Kestrel-9-lagoon"}"#, BadSetup::Password),
        (r#"{"password":987654321012}"#, BadSetup::Password),
        (r#"{"database":"elsewhere"}"#, BadSetup::Database),
        (r#"{"title":5}"#, BadSetup::Kind(title.clone())),
        (r#"{"title":["a,b"]}"#, BadSetup::List(title.clone())),
        (r#"{"admin":"ada"}"#, BadSetup::NotTaken { name: admin, known: vec![title.clone()] }),
        ("[]", BadSetup::NoNames),
        ("{", BadSetup::NoJson { line: 1 }),
    ] {
        assert_eq!(check_values(text.as_bytes(), &step), Err(bad.clone()));
        assert!(!bad.sentence().contains("Kestrel") && !bad.sentence().contains("987"), "{}", bad.sentence());
    }
}

fn server(name: &str, app: Word, order: Option<(u8, Stage)>) -> ProxySites {
    let mut row = SiteInfo::from_json(&serde_json::json!({ "host": HOST, "mode": "auto", "staged": [], "previews": { "count": 0, "open": 0, "last_end": 0 }, "bytes": 0, "changed": 0 })).unwrap();
    row.services.app = Some(ServiceState::new(1, app, 1, ""));
    row.services.setup = order.map(|(id, state)| Outcome { at: 1, id: azlin_sdt::text::hex(&[id; 16]), what: Do::Setup, state, said: "words".to_string() });
    ProxySites { proxy: name.to_string(), address: String::new(), sites: Ok(vec![row]), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }
}

const STEP: Stage = Stage::Refused(Why::Step);
const OTHER: Stage = Stage::Waits(For::OtherServer);
const MAYBE: Stage = Stage::NoAnswer(Silence::MaybeDone);

#[test]
fn an_order_is_over_when_the_site_answers() {
    let end = |proxies: Vec<ProxySites>, waited| end_of(&Listing { proxies }, HOST, &[1; 16], waited);
    let words = |stage: Stage| Some(End::new(stage, "words"));
    // Set up, and its app has not started yet.
    assert_eq!(end(vec![server("a", Word::Starting, Some((1, Stage::Done)))], 0), None);
    assert_eq!(end(vec![server("a", Word::Ready, Some((1, Stage::Done))), server("b", Word::Starting, Some((1, OTHER)))], 0), words(Stage::Done));
    // An order before this one says nothing about it.
    assert_eq!(end(vec![server("a", Word::Ready, Some((2, Stage::Done)))], 0), None);
    assert_eq!(end(vec![server("a", Word::Ready, Some((1, Stage::WasThere))), server("b", Word::Ready, Some((1, Stage::Runs)))], 0), None);
    assert_eq!(end(vec![server("a", Word::Ready, Some((1, Stage::WasThere)))], 0), words(Stage::WasThere));
    // Another one may still say that it did it.
    let there = |other: Stage| vec![server("a", Word::Ready, Some((1, Stage::WasThere))), server("b", Word::Unset, Some((1, other)))];
    assert_eq!((end(there(OTHER), 0), end(there(OTHER), OTHERS_SECONDS)), (None, words(Stage::WasThere)));
    assert_eq!(end(there(MAYBE), 0), words(MAYBE));
    assert_eq!(end(vec![server("a", Word::Unset, Some((1, STEP))), server("b", Word::Unset, Some((1, OTHER)))], 5), None);
    assert_eq!(end(vec![server("a", Word::Unset, Some((1, STEP))), server("b", Word::Unset, Some((1, OTHER)))], OTHERS_SECONDS), words(STEP));
    // One refused it, and of the other nobody knows whether it did it: that is no refusal.
    assert_eq!(end(vec![server("a", Word::Unset, Some((1, STEP))), server("b", Word::Unset, Some((1, MAYBE)))], 0), words(MAYBE));
    // A word that this program does not know is waited for, and never an end by itself.
    assert_eq!(end(vec![server("a", Word::Ready, Some((1, Stage::NotKnown)))], OTHERS_SECONDS), None);
}

#[test]
fn a_time_that_is_over_leaves_open_what_is_open() {
    let one = |state: Stage| Outcome { at: 1, id: String::new(), what: Do::Setup, state, said: String::new() };
    assert_eq!(end_in_time(&[]).stage, MAYBE);
    assert_eq!(end_in_time(&[one(OTHER), one(Stage::Runs)]).stage, Stage::Runs);
    assert_eq!(end_in_time(&[one(STEP), one(Stage::NotKnown)]).stage, Stage::NotKnown);
    assert_eq!(end_in_time(&[one(Stage::Done)]).stage, Stage::Waits(For::Version), "set up, and the app does not answer");
}

#[test]
fn another_program_reads_the_tag_and_not_the_sentence() {
    let order = |what: Do| Prepared { what, id: [1; 16], wish: Wish { outside: false, values: Vec::new(), secrets: Vec::new() }, made: None, seconds: 1 };
    for what in [Do::Setup, Do::Password] {
        for stage in [Stage::Done, Stage::WasThere, Stage::Runs, Stage::Waits(For::Database), STEP, MAYBE, Stage::NotKnown] {
            let end = End::new(stage, "the admins are ada: and bob");
            let mut out = b"web1: took it\n".to_vec();
            assert_eq!(order(what).report(HOST, &end, true, &mut out).unwrap(), end.exit());
            assert_eq!(End::read(&String::from_utf8(out).unwrap(), HOST, what), Some(end));
            assert!(!sentence(what, stage).is_empty());
        }
    }
    assert_eq!(End::read("web1: the site is set up\n", HOST, Do::Setup), None);
    let newer = format!("{{\"site\":\"{HOST}\",\"do\":\"setup\",\"setup\":\"done-in-part\"}}");
    assert_eq!(End::read(&newer, HOST, Do::Setup).unwrap().stage, Stage::NotKnown);
    assert_eq!((End::read(&newer, HOST, Do::Password), End::read(&newer, "other.example.org", Do::Setup)), (None, None));
    assert_ne!(End::new(Stage::NotKnown, "").exit(), 0);
}

#[test]
fn a_made_password_is_told_only_while_it_can_be_the_one_of_the_site() {
    let dir = TempDir::new("azproxy-order");
    for (stage, holds) in [(Stage::Done, true), (Stage::Runs, true), (MAYBE, true), (Stage::NotKnown, true), (Stage::WasThere, false), (STEP, false), (Stage::NoAnswer(Silence::NotSent), false)] {
        let file = dir.path().join("pw");
        let shown = |made: Option<PathBuf>, as_json: bool| {
            let order = Prepared { what: Do::Setup, id: [1; 16], wish: Wish { outside: false, values: Vec::new(), secrets: Vec::new() }, made: Some((Zeroizing::new("Kestrel-9-lagoon".to_string()), made)), seconds: 1 };
            order.keep().unwrap();
            let mut out = Vec::new();
            order.report(HOST, &End::new(stage, ""), as_json, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert_eq!(shown(None, false).contains("Kestrel-9-lagoon"), holds, "{stage:?}");
        assert!(!shown(Some(file.clone()), true).contains("Kestrel"), "{stage:?}");
        assert_eq!(file.is_file(), holds, "{stage:?}");
        if holds {
            std::fs::remove_file(&file).unwrap();
        }
    }
    // No server has the order: the file goes, and the next try can write it.
    let file = dir.path().join("pw");
    let order = Prepared { what: Do::Setup, id: [1; 16], wish: Wish { outside: false, values: Vec::new(), secrets: Vec::new() }, made: Some((Zeroizing::new("Kestrel-9-lagoon".to_string()), Some(file.clone()))), seconds: 1 };
    order.keep().unwrap();
    assert!(order.keep().is_err() && file.is_file());
    order.unkeep().unwrap();
    assert!(!file.exists() && order.keep().is_ok());
    // Nobody can say it: the file stays, and is named.
    let (mut out, mut told) = (Vec::new(), Vec::new());
    order.tell_unsure(&mut out, &mut told).unwrap();
    let told = String::from_utf8(told).unwrap();
    assert!(out.is_empty() && file.is_file() && told.contains(&file.display().to_string()) && !told.contains("Kestrel"), "{told}");
}

/// A deploy without an order asks the servers whether anybody reaches the site.
#[test]
fn a_version_with_a_setup_step_is_open_closed_or_not_known() {
    let row = |version: u64, word: Word, order: Option<Stage>| AppRow { version, word, order };
    let asked = |turns: Vec<Vec<AppRow>>, version: Option<u64>| {
        let (mut turns, mut seconds) = (turns.into_iter(), 0);
        let mut last = Vec::new();
        let mut ask = || {
            last = turns.next().unwrap_or_else(|| last.clone());
            last.clone()
        };
        let mut pause = || {
            seconds += ASK_SECONDS;
            seconds
        };
        stand(&mut ask, version, &mut pause)
    };
    assert_eq!(asked(vec![vec![], vec![row(7, Word::Ready, None)]], Some(7)), AppStand::Answers);
    assert_eq!(asked(vec![vec![row(7, Word::Unset, None)]], Some(7)), AppStand::Unset);
    assert_eq!(asked(vec![vec![row(7, Word::Ready, None), row(7, Word::Unset, None)]], Some(7)), AppStand::Unset, "one server shows a closed site");
    assert_eq!(asked(vec![vec![row(6, Word::Ready, None)]], Some(7)), AppStand::NotKnown, "the version before says nothing about this one");
    assert_eq!(asked(vec![vec![row(6, Word::Ready, None)]], None), AppStand::Answers);
    let runs = row(7, Word::Unset, Some(Stage::Runs));
    assert_eq!(asked(vec![vec![runs], vec![runs], vec![row(7, Word::Ready, Some(Stage::Done))]], Some(7)), AppStand::Answers, "a setup that runs is waited for");
    assert_eq!(asked(vec![vec![runs]], Some(7)), AppStand::Unset);
    assert_eq!(asked(vec![vec![]], Some(7)), AppStand::NotKnown);
    // A database that does not answer is no site that wants a setup.
    let mute = row(7, Word::NotSaid, None);
    assert_eq!(asked(vec![vec![mute]], Some(7)), AppStand::NotSaid);
    assert_eq!(asked(vec![vec![mute], vec![row(7, Word::Ready, None)]], Some(7)), AppStand::Answers, "it is waited for");
    assert_eq!(asked(vec![vec![mute, row(7, Word::Unset, None)]], Some(7)), AppStand::Unset);
    let all = [AppStand::Answers, AppStand::Unset, AppStand::NotSaid, AppStand::NotKnown];
    assert_eq!(all.map(|one| one.exit() == exit::OK), [true, false, false, false]);
    assert_eq!(all.map(|one| one.sentence("a.test", 7).is_none()), [true, false, false, false]);
}
