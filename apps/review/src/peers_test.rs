//! The session in the window, over the link crate's in-process network: nothing listens until the user says so, what two windows do together,
//! what is kept, and what the screen shows of it.

use azul_review_link::{
    advert::encode as announce,
    discovery::{MockDiscovery, Nearby},
    mock::{Knobs, MockNet},
    pairing::SeededEntropy,
    session::Answer,
};

use super::*;
use crate::{
    lib_test::{app_with_file, scratch_folder},
    peers_ui::{play, Act},
};

fn project(workspace: u64, user: &str) -> Project {
    Project { workspace, identity: "https://example.com/repo\n".to_string(), user: user.to_string() }
}

fn here(file: &str, page: u32) -> Vec<Here> {
    vec![Here { id: ScreenId::MAIN, role: Role::Review, file: file.to_string(), page, pages: 9 }]
}

/// A window that lets others join, with its file read.
fn window(computer: &str) -> Glue {
    let mut g = Glue::new(PathBuf::from("/nowhere/session.json"));
    g.computer = computer.to_string();
    assert!(!g.apply_loaded(Loaded { text: None, problem: None }));
    assert!(g.set_enabled(true));
    g
}

/// Two windows on one network, and how far their clock is.
struct Two {
    anna: Glue,
    ben: Glue,
    now: Millis,
    /// Where the window of each was sent, the last one.
    sent: [Option<(String, u32)>; 2],
    saves: usize,
}

impl Two {
    fn new() -> Self {
        let net = MockNet::with_knobs(Knobs { latency_ms: 2, discovery: true, close_loses: true, ..Knobs::default() });
        let mut two = Two { anna: window("Anna's Mac"), ben: window("Desk"), now: 1, sent: [None, None], saves: 0 };
        let hoods = [MockDiscovery::new(), MockDiscovery::new()];
        let text = |name: &str, user: &str| announce(&advert::Advert { project: advert::project_hash("https://example.com/repo\n"), name: name.to_string(), user: user.to_string(), role: Some(Role::Review) });
        hoods[0].appear(Nearby::from_announcement(&MockNet::key("ben"), &text("Desk", "Ben"), Vec::new()));
        hoods[1].appear(Nearby::from_announcement(&MockNet::key("anna"), &text("Anna's Mac", "Anna"), Vec::new()));
        two.anna.bind_with(Box::new(net.endpoint("anna")), Box::new(hoods[0].clone()), Box::new(SeededEntropy(3)), project(1, "Anna"));
        two.ben.bind_with(Box::new(net.endpoint("ben")), Box::new(hoods[1].clone()), Box::new(SeededEntropy(4)), project(1, "Ben"));
        two.run(100, "a.rs", "a.rs");
        two
    }

    fn run(&mut self, ms: u64, anna: &str, ben: &str) {
        for _ in 0..ms / 5 {
            self.now += 5;
            for (i, (g, file)) in [(&mut self.anna, anna), (&mut self.ben, ben)].into_iter().enumerate() {
                let polled = g.poll_at(self.now, here(file, 0));
                self.saves += usize::from(polled.save);
                if polled.show.is_some() {
                    self.sent[i] = polled.show;
                }
            }
        }
    }

    fn join(&mut self, answer: Answer) {
        let (anna, ben) = (MockNet::key("anna"), MockNet::key("ben"));
        play(&mut self.anna, self.now, &Act::Join(ben.clone()));
        self.run(100, "a.rs", "a.rs");
        play(&mut self.ben, self.now, &Act::Answer(anna, answer));
        play(&mut self.anna, self.now, &Act::Answer(ben, answer));
        self.run(100, "a.rs", "a.rs");
    }
}

#[test]
fn it_is_off_until_the_user_says_so_and_nothing_is_written_before_the_file_was_read() {
    let data = scratch_folder("peers-off", &[]);
    let mut g = Glue::new(data.join("session.json"));
    assert_eq!(g.status(), Status::Off);
    assert!(!g.is_stale(7), "nothing is bound for any folder");
    assert!(!g.set_enabled(true) && g.want_write().is_none(), "what is in the file is not known yet");
    assert!(!g.apply_loaded(Loaded { text: None, problem: None }));
    assert_eq!((g.status(), g.stored.key()), (Status::Off, None), "no key is made for nothing");
    assert_eq!(std::fs::read_dir(&*data).expect("the folder").count(), 0, "and no file");
    assert!(g.set_enabled(true));
    assert_eq!(g.status(), Status::Starting);
    assert!(g.is_stale(7));
    assert!(g.want_write().is_some());
    assert!(g.want_write().is_none(), "one at a time");
    assert!(g.write_ended(None).is_some(), "and the one that was asked for meanwhile");
    // a file that says on
    let mut on = Stored::default();
    on.enabled = true;
    let mut g = Glue::new(PathBuf::from("/nowhere/session.json"));
    assert!(g.apply_loaded(Loaded { text: Some(on.to_json()), problem: None }));
}

#[test]
fn two_windows_join_and_the_one_goes_where_the_other_shows() {
    let _words = crate::l10n::in_english();
    let mut two = Two::new();
    assert_eq!(two.anna.room().map(|r| r.neighbours().len()), Some(1));
    assert_eq!(two.anna.wanted_interval_ms(), POLL_IDLE_MS);
    two.join(Answer::Mine);
    assert_eq!((two.anna.status(), two.ben.status()), (Status::On(1), Status::On(1)));
    assert_eq!(two.anna.wanted_interval_ms(), POLL_ACTIVE_MS);
    assert_eq!(two.anna.said(), Some("Ben (Desk) joined"));
    assert_eq!(two.anna.stored.known.len(), 1);
    assert_eq!(two.saves, 2, "each keeps the other one");
    // "Show this page there"
    let ben = two.anna.chosen().expect("the only one");
    play(&mut two.anna, two.now, &Act::ShowThere(ben.clone()));
    two.run(100, "a.rs", "b.rs");
    assert_eq!(two.sent, [None, Some(("a.rs".to_string(), 0))]);
    // "Go there" is the window's own way
    let after = play(&mut two.anna, two.now, &Act::GoThere(ben.clone()));
    assert_eq!(after.go, Some(("b.rs".to_string(), 0)));
    // "Control"
    two.sent = [None, None];
    play(&mut two.anna, two.now, &Act::Drive(ben));
    two.run(200, "c.rs", "b.rs");
    assert_eq!(two.sent[1], Some(("c.rs".to_string(), 0)));
    assert!(two.ben.room().is_some_and(|r| r.driver_of(ScreenId::MAIN).is_some()));
    play(&mut two.ben, two.now, &Act::TakeBack);
    two.run(100, "c.rs", "b.rs");
    assert_eq!(two.anna.said(), Some("Ben (Desk) controls the screen again"));
    // the word goes after a while
    two.run(SAID_MS + 100, "c.rs", "b.rs");
    assert_eq!(two.anna.said(), None);
    // and with "Off" everybody hears of it, and what was joined stays known
    assert!(two.ben.set_enabled(false));
    two.run(100, "c.rs", "b.rs");
    assert_eq!((two.anna.status(), two.ben.status()), (Status::On(0), Status::Off));
    assert_eq!(two.ben.stored.known.len(), 1);
}

/// Two programs on one data folder: the first one has the file and the key. What the second one would write is over what the first one keeps.
#[test]
fn a_second_program_on_the_same_data_writes_nothing_until_the_first_one_is_off() {
    let data = scratch_folder("peers-lock", &[]);
    let path = data.join("session.json");
    let program = || {
        let mut g = Glue::new(path.clone());
        g.apply_loaded(companion_io::look(&path));
        g
    };
    let write = |g: &mut Glue| {
        let job = g.want_write();
        if let Some((to, bytes)) = &job {
            companion_io::write_private(to, bytes).expect("it is written");
            g.write_ended(None);
        }
        job.is_some()
    };
    let (mut first, mut second) = (program(), program());
    first.set_enabled(true);
    first.stored.set_key([7; 32]);
    first.stored.set_known(&[azul_review_link::access::TrustRecord { peer: "ben".to_string(), name: "Ben".to_string(), kind: azul_review_link::access::PeerKind::Person, group: azul_review_link::access::TrustGroup::Collaborator }]);
    assert!(write(&mut first));
    assert!(second.set_enabled(true), "it may be used all the same");
    assert!(!write(&mut second), "but it keeps nothing");
    // the first one forgets somebody and goes off; now the second one may have the file, and reads it before it writes
    first.forget("ben");
    assert!(write(&mut first));
    first.set_enabled(false);
    assert!(write(&mut first));
    assert!(!second.set_name(""), "a field that is left as it was");
    assert!(second.lock.is_none(), "takes nothing");
    second.set_name("Desk");
    assert!(write(&mut second));
    let kept = Stored::parse(&companion_io::look(&path).text.expect("a file")).0;
    assert_eq!((kept.name.as_str(), kept.key(), kept.known.len()), ("Desk", Some([7; 32]), 0));
}

#[test]
fn a_page_that_comes_while_the_pen_is_down_waits_until_it_is_up() {
    let mut g = window("Mac");
    let to = |page: u32| Some(("a.rs".to_string(), page));
    let at = |page: u32| ("here.rs".to_string(), page);
    assert_eq!(g.to_show(1, to(1), at(0), false), to(1));
    assert_eq!(g.to_show(2, to(2), at(0), true), None);
    assert_eq!(g.to_show(3, to(3), at(0), true), None, "only the newest counts");
    assert_eq!(g.to_show(4, None, at(0), false), to(3));
    assert_eq!(g.to_show(5, None, at(0), false), None);
    assert_eq!(g.to_show(6, to(4), at(0), true), None);
    play(&mut g, 7, &Act::TakeBack);
    assert_eq!(g.to_show(8, None, at(0), false), None, "whoever takes the screen back is not sent away afterwards");
    assert_eq!(g.to_show(9, to(5), at(0), true), None);
    assert_eq!(g.to_show(10, None, at(1), false), None, "nor is one who has gone elsewhere himself");
    assert_eq!(g.to_show(11, to(6), at(0), true), None);
    assert_eq!(g.to_show(12 + WAITS_MS, None, at(0), false), None, "nor long after the other one has let go");
}

#[test]
fn a_file_that_is_not_here_is_not_looked_for_at_every_page_and_is_looked_for_again() {
    let _words = crate::l10n::in_english();
    let mut g = window("Mac");
    g.not_here("src/new.rs");
    let now = g.now();
    assert_eq!(g.said(), Some("new.rs is not in this folder"));
    assert!(g.is_missing(now, "src/new.rs") && !g.is_missing(now, "src/lib.rs"));
    assert!(!g.is_missing(now + MISSING_MS, "src/new.rs"), "a pull may have brought it");
    g.own_way();
    assert!(!g.is_missing(now, "src/new.rs"), "whoever presses a key for it wants it now");
}

#[test]
fn a_name_that_turns_the_text_around_it_or_is_very_long_is_shown_plain() {
    assert_eq!(file_words("src/deep/lib.rs"), "lib.rs");
    assert_eq!(file_words("a/x\u{202E}sr.exe"), "xsr.exe");
    assert!(file_words(&"n".repeat(1_000)).chars().count() <= MAX_FILE_CHARS + 1);
}

#[test]
fn another_folder_is_another_session() {
    let _words = crate::l10n::in_english();
    let mut two = Two::new();
    two.join(Answer::Person);
    assert!(!two.anna.is_stale(1) && two.anna.is_stale(2));
    two.anna.close();
    assert_eq!(two.anna.status(), Status::Starting);
    two.run(100, "a.rs", "a.rs");
    assert_eq!(two.ben.said(), Some("Anna (Anna's Mac) left"), "the word arrives: left, not lost");
    assert_eq!(two.ben.status(), Status::On(0));
    two.run(1_000, "a.rs", "a.rs");
    assert!(two.anna.ending.is_empty(), "and then the endpoint is closed");
}

#[test]
fn a_name_is_the_users_or_the_systems() {
    let _words = crate::l10n::in_english();
    let mut g = window("Anna's Mac");
    assert_eq!(g.name(), "Anna's Mac");
    assert!(g.set_name(" Desk\n "));
    assert_eq!(g.name(), "Desk");
    assert!(!g.set_name("Desk"));
    assert!(g.set_name(""));
    assert_eq!((g.name(), g.stored.name.as_str()), ("Anna's Mac", ""));
    // the name is told at the binding: with nobody there it is bound anew, a session that is going stays
    let mut two = Two::new();
    two.join(Answer::Mine);
    assert!(two.anna.set_name("Other"));
    assert_eq!(two.anna.status(), Status::On(1));
}

#[test]
fn what_the_dump_says_has_no_key_in_it() {
    let _words = crate::l10n::in_english();
    let mut two = Two::new();
    two.anna.stored.set_key([0xcd; 32]);
    two.join(Answer::Person);
    let json = two.anna.json();
    assert_eq!((json["status"].as_str(), json["members"][0]["who"].as_str(), json["has_key"].as_bool()), (Some("on"), Some("Ben (Desk)"), Some(true)));
    assert!(!json.to_string().contains("cdcd"), "{json}");
    assert!(!json.to_string().contains(&MockNet::key("ben")), "nor who the others are to the network");
}

#[test]
fn the_window_tells_its_file_and_its_page() {
    let mut s = app_with_file();
    let file = s.file().expect("a file is open").display.clone();
    s.visible_page = 1;
    let place = place_of(&s);
    assert_eq!((place.len(), place[0].file.as_str(), place[0].page), (1, file.as_str(), 1));
    assert!(!place[0].file.starts_with('/'), "never where the folder is");
}
