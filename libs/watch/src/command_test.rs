use std::fs;

use super::*;
use crate::{
    desk::write_json,
    help::{alert, id, Net, NOW},
};

/// The computer "two" has the owner's key; "one" is asked directly.
struct Test {
    net: Net,
    own: Desk,
    other: Desk,
}

impl Test {
    fn new() -> Test {
        let net = Net::new();
        Test { own: net.desk_two(), other: net.desk_one(), net }
    }

    fn run(&self, words: &str) -> Result<Vec<String>, String> {
        run(self, &words.split(' ').filter(|word| !word.is_empty()).map(String::from).collect::<Vec<_>>())
    }

    fn state(&self, name: &str, is_whole: bool) {
        let mut items = Items::default();
        items.put(Item::new(Kind::Service, name), Mark::Line { digest: "aa".into() });
        write_json(&self.other.own_folder().join("state.json"), &State { at_ms: now_ms(), is_whole, items, left_out: Vec::new() }).unwrap();
    }
}

impl Program for Test {
    fn name(&self) -> &str {
        "azci"
    }
    fn desk(&self) -> &Desk {
        &self.own
    }
    fn owner(&self) -> Result<Arc<SigningKeys>, String> {
        Ok(self.net.owner.clone())
    }
    fn ask(&self, server: &str, question: &[u8]) -> Result<Vec<u8>, String> {
        assert_eq!(server, self.other.own());
        Ok(self.other.answer(&id(&self.net.two), question, now_ms()))
    }
    fn switch(&self, to: Switch) -> Result<Vec<String>, String> {
        Ok(vec![format!("{to:?}")])
    }
}

#[test]
fn only_the_state_that_was_shown_is_signed() {
    let test = Test::new();
    assert!(test.run("approve one").unwrap_err().contains("no watch"));
    test.state("/a", false);
    let digest = |lines: Vec<String>| lines.last().unwrap().rsplit(' ').next().unwrap().to_string();
    assert!(!test.run("approve one").unwrap().join("\n").contains("to sign it"), "not whole yet");
    test.state("/a", true);
    let shown = digest(test.run("approve one").unwrap());
    // somebody changes it between the look and the signature
    test.state("/evil", true);
    assert!(test.run(&format!("approve one --state {shown}")).unwrap_err().contains("another state"));
    assert!(test.run("approve one --state ").is_err());
    assert!(test.run("approve one --state a").is_err());
    test.state("/a", true);
    test.run(&format!("approve one --state {shown}")).unwrap();
    for desk in [&test.own, &test.other] {
        assert_eq!(desk.baseline(test.other.own()).unwrap().items.0.len(), 1);
    }
    // the same state again has nothing to show but its line
    assert_eq!(test.run("approve one").unwrap().len(), 2);
}

#[test]
fn an_announced_program_has_its_digest_and_its_time() {
    let test = Test::new();
    let file = test.net.folder.write("new", "program");
    let words = format!("expect one --program /usr/bin/azci --file {}", file.display());
    test.run(&words).unwrap();
    let expected = test.other.expected(now_ms());
    assert_eq!(expected[0].start, Start::NotAgain, "a file that is copied by hand starts no watch");
    assert_eq!(expected[0].items, vec![(Item::new(Kind::Program, "/usr/bin/azci"), Comes::As { digest: crate::digest(b"program") })]);
    assert!(test.run(&format!("{words} --minutes 61")).is_err() && test.run(&format!("{words} --minutes 0")).is_err());
    assert!(test.run("expect one --program /x").is_err() && test.run("expect nobody --program /x --file /x").is_err());
}

#[test]
fn alerts_are_shown_and_seen() {
    let test = Test::new();
    assert_eq!(test.run("").unwrap().last().unwrap(), "no alerts");
    let what = What::Added { item: Item::new(Kind::Key, "a\u{1b}[2J"), is: Mark::Line { digest: "aa".into() }, cause: crate::alert::Cause::NotSaid };
    let name = test.own.take_alert(&Signed::sign(&alert(&test.net.one, 1, what), &test.net.one).unwrap(), NOW).unwrap().name;
    assert!(test.run("").unwrap().last().unwrap().starts_with("* critical"));
    for words in ["show", "prompt"] {
        let text = test.run(&format!("{words} {name}")).unwrap().join("\n");
        assert!(text.contains(&name) && !text.contains('\u{1b}'), "{text}");
    }
    assert_eq!(test.run("seen --all").unwrap(), ["1 alerts seen"]);
    assert!(test.run("").unwrap().last().unwrap().starts_with("  critical"));
    assert!(test.run("show nothing").is_err() && test.run("rubbish").unwrap_err().contains("azci alert show ID"));
    assert!(Board::parse(&test.run("--json").unwrap()[0]).is_ok());
    assert!(fs::read_dir(test.own.own_folder()).is_err(), "no watch ran here");
}

#[test]
fn an_update_announces_the_programs_where_the_server_has_them_and_no_others() {
    let test = Test::new();
    let file = test.net.folder.write("new-program", "new");
    assert!(expect_programs(&test, "one", &[("azproxy", &file)]).unwrap_err().contains("no watch"));
    let mut items = Items::default();
    items.put(Item::new(Kind::Program, "/opt/x/azproxy"), Mark::Line { digest: "aa".into() });
    items.put(Item::new(Kind::Service, "/etc/azproxy"), Mark::Line { digest: "aa".into() });
    write_json(&test.other.own_folder().join("state.json"), &State { at_ms: now_ms(), is_whole: true, items, left_out: Vec::new() }).unwrap();
    assert_eq!(expect_programs(&test, "one", &[("wasmer", &file)]), Ok(Told::Nothing));
    assert!(matches!(expect_programs(&test, "one", &[("azproxy", &file), ("wasmer", &file)]), Ok(Told::Announced(_))));
    let held = test.other.expected(now_ms());
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].items, [(Item::new(Kind::Program, "/opt/x/azproxy"), Comes::As { digest: program_digest(&file).unwrap() })]);
}

/// Fails when an install announces only what the server has in its list: a new program is not in it yet.
#[test]
fn an_install_announces_what_the_server_does_not_have_yet() {
    let test = Test::new();
    let items = vec![
        (Item::new(Kind::Program, "/usr/local/bin/azrun"), Comes::As { digest: crate::digest(b"runner") }),
        (Item::new(Kind::User, "azrun"), Comes::Account { home: "/var/lib/azrun".into(), shell: "/usr/sbin/nologin".into() }),
    ];
    let Ok(Told::Announced(end)) = expect_new(&test, "one", items.clone()) else { panic!("it was not announced") };
    let held = test.other.expected(now_ms());
    assert_eq!((held[0].start, &held[0].items), (Start::Again, &items));
    // the install is done, or stopped before its first change
    assert!(test.ask(test.other.own(), end.words()).unwrap().starts_with(b"{\"t\":\"taken\""));
    assert!(test.other.expected(now_ms() + crate::desk::STILL_SEEN_MS + 1).is_empty());
}

#[test]
fn a_way_back_announces_the_program_of_before_without_a_digest_from_the_server() {
    let test = Test::new();
    let mut items = Items::default();
    items.put(Item::new(Kind::Program, "/opt/x/azproxy"), Mark::Line { digest: "aa".into() });
    write_json(&test.other.own_folder().join("state.json"), &State { at_ms: now_ms(), is_whole: true, items, left_out: Vec::new() }).unwrap();
    assert!(matches!(expect_way_back(&test, "one", &["azproxy", "azrun"]), Ok(Told::Announced(_))));
    assert_eq!(test.other.expected(now_ms())[0].items, [(Item::new(Kind::Program, "/opt/x/azproxy"), Comes::Before)]);
}
