//! Several AzReviews in one session, over the in-process network: who is found, that nothing happens without a yes on both sides, who may show a
//! page where, what a computer that does not keep to the rules gets, and what is left when a connection ends.

use super::*;
use crate::advert::{encode as announce, project_hash, Advert};
use crate::discovery::MockDiscovery;
use crate::mock::{Knobs, MockLink, MockNet};
use crate::pairing::{EntropyError, SeededEntropy};

const MAIN: ScreenId = ScreenId::MAIN;

struct Node {
    name: &'static str,
    session: Session<MockLink>,
    hood: MockDiscovery,
    events: Vec<SessionEvent>,
}

struct Room {
    net: MockNet,
    nodes: Vec<Node>,
    now: Millis,
}

fn me(name: &str, project: &str) -> Me {
    Me { computer: format!("{name}'s computer"), user: name.to_string(), app_version: "0.1.0".to_string(), project: project_hash(project) }
}

fn page(file: &str, page: u32) -> Vec<Here> {
    vec![Here { id: MAIN, role: Role::Review, file: file.to_string(), page, pages: 20 }]
}

fn text_of(name: &str, project: &str) -> String {
    announce(&Advert { project: project_hash(project), name: format!("{name}'s computer"), user: name.to_string(), role: Some(Role::Review) })
}

impl Room {
    /// Computers on one network, all with the same project open.
    fn of(names: &[&'static str]) -> Self {
        let mut room = Room { net: MockNet::with_knobs(Knobs { latency_ms: 3, discovery: true, close_loses: true, ..Knobs::default() }), nodes: Vec::new(), now: 1 };
        for name in names {
            room.enter(name, "azul", Vec::new());
        }
        room.run(100);
        room
    }

    fn enter(&mut self, name: &'static str, project: &str, known: Vec<TrustRecord>) {
        let hood = MockDiscovery::new();
        for other in &self.nodes {
            hood.appear(Nearby::from_announcement(&MockNet::key(other.name), &text_of(other.name, "azul"), Vec::new()));
            other.hood.appear(Nearby::from_announcement(&MockNet::key(name), &text_of(name, project), Vec::new()));
        }
        let seed = name.bytes().fold(11, |s, b| s * 31 + u64::from(b));
        let mut session = Session::new(self.net.endpoint(name), Box::new(hood.clone()), me(name, project), Box::new(SeededEntropy(seed)));
        session.load_known(known);
        session.set_here(self.now, page("README.md", 0));
        self.nodes.push(Node { name, session, hood, events: Vec::new() });
    }

    fn run(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(5) {
            self.now += 5;
            for node in &mut self.nodes {
                node.events.extend(node.session.poll(self.now));
            }
        }
    }

    fn at(&mut self, name: &str) -> &mut Node {
        self.nodes.iter_mut().find(|n| n.name == name).expect("it is in the room")
    }

    fn does(&mut self, name: &str, f: impl FnOnce(&mut Session<MockLink>, Millis)) {
        let now = self.now;
        f(&mut self.at(name).session, now);
        self.run(100);
    }

    fn members(&mut self, name: &str) -> Vec<String> {
        let mut ids: Vec<String> = self.at(name).session.members().into_iter().map(|m| m.who.user).collect();
        ids.sort();
        ids
    }

    /// `a` asks `b`, and both answer.
    fn join(&mut self, a: &str, b: &str, a_says: Answer, b_says: Answer) {
        let (ka, kb) = (MockNet::key(a), MockNet::key(b));
        self.does(a, |s, now| s.join(now, &kb));
        self.does(b, |s, now| s.answer(now, &ka, b_says));
        self.does(a, |s, now| s.answer(now, &kb, a_says));
    }

    /// The pages that were shown for somebody at `name` since the last look.
    fn shown(&mut self, name: &str) -> Vec<(String, u32)> {
        let node = self.at(name);
        std::mem::take(&mut node.events)
            .into_iter()
            .filter_map(|e| match e {
                SessionEvent::Show { file, page, .. } => Some((file, page)),
                _ => None,
            })
            .collect()
    }

    /// `name` does what it is told: the pages that are to be shown are its place now.
    fn obey(&mut self, name: &str) -> Vec<(String, u32)> {
        let shown = self.shown(name);
        if let Some((file, at)) = shown.last().cloned() {
            self.does(name, |s, now| s.set_here(now, page(&file, at)));
        }
        shown
    }
}

fn code_at(room: &mut Room, name: &str) -> Option<(u32, bool, bool)> {
    room.at(name).session.questions().into_iter().find_map(|q| match q {
        Question::Join { code, known, we_asked, .. } => Some((code, known, we_asked)),
        _ => None,
    })
}

// ---- finding and joining

#[test]
fn a_neighbour_is_offered_and_nothing_is_sent_to_it() {
    let mut room = Room::of(&["anna", "ben"]);
    let there = room.at("anna").session.neighbours();
    assert_eq!(there.len(), 1);
    assert_eq!((there[0].who.user.as_str(), there[0].who.computer.as_str(), there[0].known), ("ben", "ben's computer", None));
    assert_eq!(room.net.open_connections(), 0, "nobody is dialed before somebody says so");
    // another project, another kind of program, a phone's host: none of them is a review to join
    room.enter("carl", "another project", Vec::new());
    let hood = room.at("anna").hood.clone();
    hood.appear(Nearby::from_announcement("printer", "printer/1", Vec::new()));
    hood.appear(Nearby::from_announcement("phone-host", &announce(&Advert { project: project_hash("azul"), name: "x".to_string(), user: String::new(), role: Some(Role::Host) }), Vec::new()));
    room.run(100);
    assert_eq!(room.at("anna").session.neighbours().len(), 1);
    // "Not now" is an answer
    assert_eq!(room.at("anna").session.offer().map(|n| n.who.user), Some("ben".to_string()));
    room.does("anna", |s, _| s.not_now(&MockNet::key("ben")));
    assert_eq!(room.at("anna").session.offer(), None);
    assert_eq!(room.at("anna").session.neighbours().len(), 1, "he is there all the same, for who looks for him");
    // somebody makes up one computer after the other: after some "Not now" nobody is offered any more
    let mut told = 1;
    for i in 0..20 {
        let hood = room.at("anna").hood.clone();
        hood.appear(Nearby::from_announcement(&format!("made-up-{i}"), &text_of("x", "azul"), Vec::new()));
        room.run(20);
        if let Some(n) = room.at("anna").session.offer() {
            told += 1;
            room.does("anna", |s, _| s.not_now(&n.who.id));
        }
    }
    assert_eq!(told, MAX_NOT_NOW);
}

#[test]
fn a_joining_shows_one_code_on_both_sides_and_needs_a_yes_on_both() {
    let mut room = Room::of(&["anna", "ben"]);
    let (anna, ben) = (MockNet::key("anna"), MockNet::key("ben"));
    room.does("anna", |s, now| s.join(now, &ben));
    let (code_a, known_a, asked_a) = code_at(&mut room, "anna").expect("anna sees the code");
    let (code_b, known_b, asked_b) = code_at(&mut room, "ben").expect("ben sees the code");
    assert_eq!(code_a, code_b);
    assert_eq!((known_a, known_b, asked_a, asked_b), (false, false, true, false));
    assert!(room.members("anna").is_empty() && room.members("ben").is_empty());
    room.does("ben", |s, now| s.answer(now, &anna, Answer::Person));
    assert!(room.members("anna").is_empty() && room.members("ben").is_empty(), "one yes is not two");
    assert!(room.at("ben").session.questions().iter().any(|q| matches!(q, Question::Waiting { code: Some(c), .. } if *c == code_b)));
    room.does("anna", |s, now| s.answer(now, &ben, Answer::Mine));
    assert_eq!((room.members("anna"), room.members("ben")), (vec!["ben".to_string()], vec!["anna".to_string()]));
    // each side says for itself what the other one is
    let (of_ben, of_anna) = (room.at("anna").session.members()[0].clone(), room.at("ben").session.members()[0].clone());
    assert_eq!((of_ben.mine, of_ben.lets_us), (true, false));
    assert_eq!((of_anna.mine, of_anna.lets_us), (false, true));
    assert_eq!(of_ben.screens[0].file, "README.md", "from now on each sees where the other one is");
    assert!(room.at("anna").session.questions().is_empty() && room.at("anna").session.neighbours().is_empty());
    assert!(room.at("anna").events.contains(&SessionEvent::Keep));
    assert_eq!(room.at("ben").session.known()[0].group, TrustGroup::Collaborator);
}

#[test]
fn a_no_ends_it_and_holds_for_a_while_and_after_three_nobody_new_may_ask() {
    let mut room = Room::of(&["anna", "ben", "carl", "dora", "emil"]);
    let ben = MockNet::key("ben");
    for name in ["anna", "carl", "dora"] {
        room.does(name, |s, now| s.join(now, &ben));
        assert!(code_at(&mut room, "ben").is_some(), "{name} asks");
        room.does("ben", |s, now| s.answer(now, &MockNet::key(name), Answer::No));
        assert!(room.at(name).events.iter().any(|e| matches!(e, SessionEvent::NotJoined(_, Refused::Declined))), "{name}");
        assert!(room.at(name).session.questions().is_empty());
        room.at(name).events.clear();
    }
    room.does("anna", |s, now| s.join(now, &ben));
    assert_eq!(code_at(&mut room, "ben"), None, "she was told no a moment ago");
    room.does("emil", |s, now| s.join(now, &ben));
    assert_eq!(code_at(&mut room, "ben"), None, "and somebody new is not asked about either, for now");
    room.run(DECLINED_MS + 1_000);
    room.does("emil", |s, now| s.join(now, &ben));
    assert!(code_at(&mut room, "ben").is_some());
}

#[test]
fn a_question_nobody_answers_ends_by_itself() {
    let mut room = Room::of(&["anna", "ben"]);
    room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
    room.run(CONFIRM_TIMEOUT_MS - 10_000);
    assert!(code_at(&mut room, "anna").is_some() && code_at(&mut room, "ben").is_some(), "two people may take their time over six digits");
    room.run(11_000);
    for name in ["anna", "ben"] {
        assert!(room.at(name).session.questions().is_empty() && room.members(name).is_empty(), "{name}");
    }
    assert_eq!(room.net.open_connections(), 0);
    // and a computer that is not there any more is told of, not waited for
    room.run(DECLINED_MS);
    room.net.set_knobs(Knobs { down: true, discovery: true, ..Knobs::default() });
    room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
    room.run(JOIN_DIAL_MS + 1_000);
    assert!(room.at("anna").session.questions().is_empty());
    assert!(room.at("anna").events.iter().any(|e| matches!(e, SessionEvent::NotJoined(_, Refused::NoAnswer))));
}

#[test]
fn two_who_press_join_at_once_are_joined_over_one_connection() {
    let mut room = Room::of(&["anna", "ben"]);
    let (anna, ben, now) = (MockNet::key("anna"), MockNet::key("ben"), room.now);
    room.at("anna").session.join(now, &ben);
    room.at("ben").session.join(now, &anna);
    room.run(200);
    assert_eq!(room.net.open_connections(), 1);
    let (a, b) = (code_at(&mut room, "anna").expect("a code"), code_at(&mut room, "ben").expect("a code"));
    assert_eq!(a.0, b.0);
    room.does("anna", |s, now| s.answer(now, &ben, Answer::Mine));
    room.does("ben", |s, now| s.answer(now, &anna, Answer::Mine));
    assert_eq!((room.members("anna").len(), room.members("ben").len()), (1, 1));
}

#[test]
fn without_random_bytes_nobody_joins() {
    struct Dry;
    impl Entropy for Dry {
        fn fill(&mut self, _: &mut [u8]) -> Result<(), EntropyError> {
            Err(EntropyError)
        }
    }
    let mut room = Room::of(&["anna", "ben"]);
    room.at("anna").session.entropy = Box::new(Dry);
    room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
    assert_eq!((code_at(&mut room, "anna"), code_at(&mut room, "ben")), (None, None));
    room.does("ben", |s, now| s.join(now, &MockNet::key("anna")));
    assert_eq!(code_at(&mut room, "ben"), None);
    assert!(room.members("ben").is_empty());
}

// ---- coming back

#[test]
fn an_own_computer_comes_back_by_itself_and_a_person_is_asked_about_again() {
    for (says, comes_back) in [(Answer::Mine, true), (Answer::Person, false)] {
        let mut room = Room::of(&["anna", "ben"]);
        room.join("anna", "ben", says, says);
        assert_eq!(room.members("anna").len(), 1);
        // ben's program ends and starts again, with what it kept
        let known = room.at("ben").session.known().to_vec();
        let now = room.now;
        room.at("ben").session.close(now);
        room.run(100);
        assert!(room.members("anna").is_empty(), "it said that it left");
        room.nodes.retain(|n| n.name != "ben");
        room.at("anna").hood.vanish(&MockNet::key("ben"));
        room.run(100);
        room.enter("ben", "azul", known);
        room.run(3_000);
        assert_eq!(room.members("anna").len(), usize::from(comes_back), "{says:?}");
        if !comes_back {
            assert_eq!(room.at("anna").session.neighbours()[0].known, Some(TrustGroup::Collaborator));
            room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
            let (_, known, _) = code_at(&mut room, "ben").expect("ben is asked");
            assert!(known, "his key is known: there is no code to compare");
            room.does("ben", |s, now| s.answer(now, &MockNet::key("anna"), Answer::Person));
            assert_eq!(room.members("anna").len(), 1, "for anna pressing Join was the yes");
        }
    }
}

/// The word that somebody leaves may not arrive: his computer was off the network, or its program was ended.
#[test]
fn who_left_unheard_is_asked_about_again_and_an_own_computer_that_was_away_stays_out() {
    let mut room = Room::of(&["anna", "ben", "mac"]);
    let (anna, ben, mac) = (MockNet::key("anna"), MockNet::key("ben"), MockNet::key("mac"));
    room.join("anna", "ben", Answer::Person, Answer::Person);
    room.join("anna", "mac", Answer::Mine, Answer::Mine);
    let now = room.now;
    room.net.kill_connections(now, "anna");
    room.run(30);
    room.does("anna", |s, now| s.leave(now));
    room.run(REJOIN_MAX_MS);
    assert!(room.members("anna").is_empty(), "nobody comes back by himself, also not the one that was away");
    room.does("anna", |s, now| s.join(now, &ben));
    assert!(room.members("ben").is_empty(), "his yes was for the time before she left");
    room.does("ben", |s, now| s.answer(now, &anna, Answer::Person));
    assert_eq!(room.members("ben"), vec!["anna".to_string()]);
    room.does("anna", |s, now| s.join(now, &mac));
    assert_eq!(room.members("mac"), vec!["anna".to_string()], "her own computer asks nobody");
}

#[test]
fn the_last_word_arrives_before_the_connection_ends() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Mine, Answer::Mine);
    room.does("anna", |s, now| s.leave(now));
    assert!(room.at("ben").events.iter().any(|e| matches!(e, SessionEvent::Gone(_, Gone::Left))), "left, not lost");
    room.run(LAST_WORD_MS + 50);
    assert_eq!(room.net.open_connections(), 0);
}

#[test]
fn a_lost_connection_is_made_again_and_the_yes_to_a_person_holds() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Person, Answer::Person);
    let now = room.now;
    room.net.kill_connections(now, "ben");
    room.run(50);
    assert!(room.members("anna").is_empty());
    assert!(room.at("anna").events.iter().any(|e| matches!(e, SessionEvent::Gone(_, Gone::Lost))));
    room.run(REJOIN_FIRST_MS + 3_000);
    assert_eq!((room.members("anna").len(), room.members("ben").len()), (1, 1));
    assert_eq!(room.net.open_connections(), 1);
}

#[test]
fn an_own_computer_that_has_forgotten_this_one_sees_the_code_again() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Mine, Answer::Mine);
    room.does("ben", |s, now| s.forget(now, &MockNet::key("anna")));
    room.run(REJOIN_MAX_MS);
    assert!(room.members("anna").is_empty(), "it does not come back by itself");
    room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
    assert_eq!(code_at(&mut room, "ben").map(|c| c.1), Some(false));
    assert!(room.at("anna").session.questions().iter().any(|q| matches!(q, Question::Waiting { code: Some(_), .. })), "anna sees the code she is to compare");
    room.does("ben", |s, now| s.answer(now, &MockNet::key("anna"), Answer::Mine));
    assert_eq!(room.members("anna").len(), 1);
}

#[test]
fn who_leaves_is_gone_everywhere_and_does_not_come_back_by_itself() {
    let mut room = Room::of(&["anna", "ben", "carl"]);
    room.join("anna", "ben", Answer::Mine, Answer::Mine);
    room.join("anna", "carl", Answer::Person, Answer::Person);
    assert_eq!(room.members("anna"), vec!["ben".to_string(), "carl".to_string()]);
    room.does("anna", |s, now| s.leave(now));
    room.run(REJOIN_MAX_MS + 1_000);
    for name in ["anna", "ben", "carl"] {
        assert!(room.members(name).is_empty(), "{name}");
    }
    assert!(!room.at("anna").session.known().is_empty(), "leaving is not forgetting");
    room.does("anna", |s, now| s.join(now, &MockNet::key("ben")));
    assert_eq!(room.members("anna"), vec!["ben".to_string()], "an own computer needs no second yes");
}

// ---- screens

/// Anna's two computers and one of Ben, all in one session.
fn desk() -> Room {
    let mut room = Room::of(&["mac", "linux", "ben"]);
    room.join("mac", "linux", Answer::Mine, Answer::Mine);
    room.join("mac", "ben", Answer::Person, Answer::Person);
    for name in ["mac", "linux", "ben"] {
        room.at(name).events.clear();
    }
    room
}

#[test]
fn an_own_screen_is_driven_at_once_and_taken_back_at_once() {
    let mut room = desk();
    let (mac, linux) = (MockNet::key("mac"), MockNet::key("linux"));
    room.does("mac", |s, now| s.claim(now, &linux, MAIN));
    assert_eq!(room.at("mac").session.lead(), &Lead::Held { id: linux.clone(), screen: MAIN });
    assert_eq!(room.at("linux").session.driver_of(MAIN).map(|w| w.id), Some(mac.clone()));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 4)));
    room.run(300);
    assert_eq!(room.obey("linux").last(), Some(&("src/lib.rs".to_string(), 4)));
    room.run(300);
    assert_eq!(room.at("mac").session.members().iter().find(|m| m.who.id == linux).map(|m| m.screens[0].hold), Some(Hold::You));
    // the person in front of it moves by hand: nothing is taken away from him, and nothing goes back to the mac
    room.does("linux", |s, now| s.set_here(now, page("src/lib.rs", 9)));
    room.run(300);
    assert!(room.shown("mac").is_empty());
    room.does("linux", |s, now| s.take_back(now, MAIN));
    assert_eq!(room.at("mac").session.lead(), &Lead::None);
    assert!(room.at("mac").events.iter().any(|e| matches!(e, SessionEvent::LeadEnded(_))));
    room.does("mac", |s, now| s.set_here(now, page("src/main.rs", 0)));
    room.run(300);
    assert!(room.shown("linux").is_empty(), "a screen that was taken back stays where it is");
}

#[test]
fn a_persons_screen_is_driven_after_his_yes_and_not_after_his_no() {
    let mut room = desk();
    let ben = MockNet::key("ben");
    room.does("mac", |s, now| s.claim(now, &ben, MAIN));
    assert!(matches!(room.at("mac").session.lead(), Lead::Asked { .. }));
    assert!(matches!(room.at("ben").session.questions().as_slice(), [Question::Claim { who, screen: MAIN }] if who.user == "mac"));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 4)));
    room.run(300);
    assert!(room.shown("ben").is_empty(), "nothing before the yes");
    room.does("ben", |s, now| s.answer_claim(now, false));
    assert_eq!(room.at("mac").session.lead(), &Lead::None);
    assert!(room.at("mac").events.iter().any(|e| matches!(e, SessionEvent::LeadRefused(who) if who.user == "ben")));
    // asked again at once, he is not bothered with it; a while later he is
    room.does("mac", |s, now| s.claim(now, &ben, MAIN));
    assert!(room.at("ben").session.questions().is_empty());
    assert_eq!(room.at("mac").session.lead(), &Lead::None);
    room.run(CLAIM_AGAIN_MS);
    room.does("mac", |s, now| s.claim(now, &ben, MAIN));
    room.does("ben", |s, now| s.answer_claim(now, true));
    room.run(300);
    assert_eq!(room.obey("ben"), vec![("src/lib.rs".to_string(), 4)]);
    room.does("mac", |s, now| s.release(now));
    assert_eq!(room.at("ben").session.driver_of(MAIN), None);
}

#[test]
fn a_page_is_shown_there_once_and_the_screen_is_free_again() {
    let mut room = desk();
    let (linux, ben) = (MockNet::key("linux"), MockNet::key("ben"));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 7)));
    let mut sent = (false, true);
    room.does("mac", |s, now| sent = (s.show_there(now, &linux, MAIN), s.show_there(now, &ben, MAIN)));
    assert_eq!(sent, (true, false), "on another person's screen nothing is shown without a yes");
    assert_eq!(room.shown("linux"), vec![("src/lib.rs".to_string(), 7)]);
    assert!(room.shown("ben").is_empty());
    assert_eq!(room.at("linux").session.driver_of(MAIN), None);
    assert_eq!(room.at("mac").session.lead(), &Lead::None);
}

#[test]
fn following_goes_along_until_one_moves_oneself_and_two_who_follow_each_other_do_not_chase() {
    let mut room = desk();
    let (mac, ben) = (MockNet::key("mac"), MockNet::key("ben"));
    room.does("ben", |s, _| s.follow(Some((&mac, MAIN))));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 2)));
    room.run(300);
    assert_eq!(room.obey("ben"), vec![("src/lib.rs".to_string(), 2)]);
    // the strip settles a page before it: still the page that was shown
    room.does("ben", |s, now| s.set_here(now, page("src/lib.rs", 1)));
    assert!(room.at("ben").session.following().is_some());
    room.does("mac", |s, _| s.follow(Some((&ben, MAIN))));
    room.run(300);
    assert_eq!(room.obey("mac"), vec![("src/lib.rs".to_string(), 1)], "the press goes to where he is");
    room.run(3_000);
    assert!(room.shown("mac").is_empty() && room.shown("ben").is_empty(), "each only goes where the other one is: nobody moves");
    room.does("ben", |s, now| s.set_here(now, page("src/main.rs", 5)));
    assert_eq!(room.at("ben").session.following(), None, "a move of one's own ends the following");
    room.run(300);
    assert_eq!(room.obey("mac"), vec![("src/main.rs".to_string(), 5)]);
}

#[test]
fn a_connection_that_ends_in_the_middle_of_a_claim_leaves_nothing_held() {
    let mut room = desk();
    let (linux, ben) = (MockNet::key("linux"), MockNet::key("ben"));
    room.does("mac", |s, now| s.claim(now, &linux, MAIN));
    let now = room.now;
    room.net.kill_connections(now, "mac");
    room.run(50);
    assert_eq!(room.at("mac").session.lead(), &Lead::None);
    assert_eq!(room.at("linux").session.driver_of(MAIN), None);
    room.run(REJOIN_FIRST_MS + 3_000);
    assert_eq!(room.at("linux").session.driver_of(MAIN), None, "coming back is no claim");
    // and in the middle of the question
    room.does("mac", |s, now| s.claim(now, &ben, MAIN));
    assert!(!room.at("ben").session.questions().is_empty());
    let now = room.now;
    room.net.kill_connections(now, "mac");
    room.run(50);
    assert!(room.at("ben").session.questions().is_empty(), "there is nobody to say yes to");
    room.does("ben", |s, now| s.answer_claim(now, true));
    assert_eq!(room.at("ben").session.driver_of(MAIN), None);
}

#[test]
fn two_own_computers_do_not_drive_each_other_in_circles() {
    let mut room = desk();
    let (mac, linux) = (MockNet::key("mac"), MockNet::key("linux"));
    room.does("mac", |s, now| s.claim(now, &linux, MAIN));
    room.does("linux", |s, now| s.claim(now, &mac, MAIN));
    assert_eq!(room.at("mac").session.lead(), &Lead::None, "the one that asked last drives");
    assert_eq!(room.at("linux").session.lead(), &Lead::Held { id: mac, screen: MAIN });
    assert_eq!(room.at("linux").session.driver_of(MAIN), None);
}

// ---- a board, handed over

/// The boards that came to `name`: from whom, what they are called, their bytes.
fn boards(room: &mut Room, name: &str) -> Vec<(String, String, Vec<u8>)> {
    let events = std::mem::take(&mut room.at(name).events);
    events
        .into_iter()
        .filter_map(|e| match e {
            SessionEvent::Gift { who, name, bytes } => Some((who.user, name, bytes)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_own_computer_gets_a_board_at_once_and_a_person_after_a_yes() {
    let mut room = desk();
    let (linux, ben) = (MockNet::key("linux"), MockNet::key("ben"));
    let board: Vec<u8> = (0..2_000_000u32).map(|i| (i % 253) as u8).collect();
    room.does("mac", |s, now| assert_eq!(s.give(now, &linux, "Parser", board.clone()), Given::Offered));
    room.run(1_000);
    assert_eq!(boards(&mut room, "linux"), vec![("mac".to_string(), "Parser".to_string(), board.clone())]);
    assert!(room.at("mac").events.iter().any(|e| matches!(e, SessionEvent::GiftTaken(who) if who.user == "linux")));

    room.does("mac", |s, now| assert_eq!(s.give(now, &ben, "Par\u{202E}ser", board.clone()), Given::Offered));
    room.does("mac", |s, now| assert_eq!(s.give(now, &linux, "another", board.clone()), Given::OneIsUnderWay));
    let asked = room.at("ben").session.questions();
    assert!(matches!(asked.as_slice(), [Question::Gift { who, name, size: 2_000_000 }] if who.user == "mac" && name == "Parser"), "{asked:?}");
    assert_eq!(room.at("mac").session.giving(), Some((ben.as_str(), None)));
    assert!(boards(&mut room, "ben").is_empty(), "nothing before the yes");
    room.does("ben", |s, now| s.answer_gift(now, true));
    room.run(1_000);
    assert_eq!(boards(&mut room, "ben").len(), 1);
    assert_eq!(room.at("mac").session.giving(), None);
}

#[test]
fn a_board_that_is_not_wanted_or_breaks_off_is_told_and_nothing_of_it_stays() {
    let mut room = desk();
    let ben = MockNet::key("ben");
    let board = vec![7u8; 8_000_000];
    let told = |room: &mut Room, what: fn(&SessionEvent) -> bool| std::mem::take(&mut room.at("mac").events).iter().filter(|e| what(e)).count();
    room.does("mac", |s, now| assert_eq!(s.give(now, &ben, "a", board.clone()), Given::Offered));
    room.does("ben", |s, now| s.answer_gift(now, false));
    assert_eq!(told(&mut room, |e| matches!(e, SessionEvent::GiftRefused(_))), 1);
    // nobody answers
    room.does("mac", |s, now| assert_eq!(s.give(now, &ben, "b", board.clone()), Given::Offered));
    room.run(GIFT_OFFER_MS + 1_000);
    assert_eq!(told(&mut room, |e| matches!(e, SessionEvent::GiftRefused(_))), 1);
    assert!(room.at("ben").session.questions().is_empty());
    // he leaves in the middle of it
    room.does("mac", |s, now| assert_eq!(s.give(now, &ben, "c", board.clone()), Given::Offered));
    let now = room.now;
    room.at("ben").session.answer_gift(now, true);
    room.run(30);
    assert!(room.at("ben").session.getting().is_some_and(|(_, percent)| percent < 100));
    let now = room.now;
    room.net.kill_connections(now, "ben");
    room.run(50);
    assert_eq!(told(&mut room, |e| matches!(e, SessionEvent::GiftLost(_))), 1);
    assert!(room.at("mac").session.giving().is_none() && room.at("ben").session.getting().is_none());
    assert!(boards(&mut room, "ben").is_empty());
    assert_eq!(room.at("mac").session.give(0, &ben, "too large", vec![0; MAX_GIFT_BYTES + 1]), Given::NotThisSize);
    assert_eq!(room.at("mac").session.give(0, "nobody", "x", vec![1]), Given::NotHere);
}

#[test]
fn a_person_does_not_offer_boards_again_and_again() {
    let mut room = desk();
    let ben = MockNet::key("ben");
    let mut asked = 0;
    for _ in 0..8 {
        room.does("mac", |s, now| assert_eq!(s.give(now, &ben, "x", vec![1; 10]), Given::Offered));
        asked += room.at("ben").session.questions().len();
        room.does("mac", |s, now| s.stop_giving(now));
    }
    assert_eq!(asked, MAX_OFFERS);
}

// ---- who does not keep to the rules

/// Ben showed a page on Anna's screen, and read on himself. "Follow" goes to her page although it was his move that brought her there.
#[test]
fn a_press_of_follow_goes_there_whoever_turned_that_page() {
    let mut room = desk();
    let (linux, ben) = (MockNet::key("linux"), MockNet::key("ben"));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 5)));
    room.does("mac", |s, now| assert!(s.show_there(now, &linux, MAIN)));
    assert_eq!(room.obey("linux"), vec![("src/lib.rs".to_string(), 5)]);
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 9)));
    room.does("mac", |s, _| s.follow(Some((&linux, MAIN))));
    assert_eq!(room.obey("mac"), vec![("src/lib.rs".to_string(), 5)]);
    // the one who is followed turns a page and back while the other's pen is down: there is nowhere to go any more, and it is said
    room.does("ben", |s, _| s.follow(None));
    let mac = MockNet::key("mac");
    room.at("ben").events.clear();
    room.does("ben", |s, now| s.set_here(now, page("src/lib.rs", 5)));
    room.does("ben", |s, _| s.follow(Some((&mac, MAIN))));
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 6)));
    room.run(300);
    room.does("mac", |s, now| s.set_here(now, page("src/lib.rs", 5)));
    room.run(300);
    let events = &room.at("ben").events;
    let of_place: Vec<&SessionEvent> = events.iter().filter(|e| matches!(e, SessionEvent::Show { .. } | SessionEvent::Stay)).collect();
    assert!(matches!(of_place.last(), Some(SessionEvent::Stay)), "{of_place:?}");
    let _ = ben;
}

/// He asks, lets go and asks again: the question comes three times in a minute and not more.
#[test]
fn a_person_does_not_ask_for_a_screen_again_and_again() {
    let mut room = desk();
    let ben = MockNet::key("ben");
    let mut asked = 0;
    for _ in 0..10 {
        room.does("mac", |s, now| s.claim(now, &ben, MAIN));
        asked += room.at("ben").session.questions().len();
        room.does("mac", |s, now| s.release(now));
    }
    assert_eq!(asked, MAX_CLAIMS);
}

#[test]
fn three_who_follow_each_other_in_a_ring_come_to_rest() {
    let mut room = Room::of(&["anna", "ben", "carl"]);
    let (anna, ben, carl) = (MockNet::key("anna"), MockNet::key("ben"), MockNet::key("carl"));
    room.join("anna", "ben", Answer::Person, Answer::Person);
    room.join("ben", "carl", Answer::Person, Answer::Person);
    room.join("carl", "anna", Answer::Person, Answer::Person);
    room.does("anna", |s, _| s.follow(Some((&ben, MAIN))));
    room.does("ben", |s, _| s.follow(Some((&carl, MAIN))));
    room.does("carl", |s, _| s.follow(Some((&anna, MAIN))));
    // two of them have turned a page, and follow all the same: two moves are under way in the ring
    room.does("ben", |s, now| s.set_here(now, page("src/lib.rs", 1)));
    room.does("ben", |s, _| s.follow(Some((&carl, MAIN))));
    room.does("carl", |s, now| s.set_here(now, page("src/lib.rs", 2)));
    room.does("carl", |s, _| s.follow(Some((&anna, MAIN))));
    let mut moves = 0;
    for round in 0..60 {
        room.run(150);
        let moved: usize = ["anna", "ben", "carl"].map(|name| room.obey(name).len()).iter().sum();
        moves += moved;
        assert!(round < 50 || moved == 0, "they still chase each other");
    }
    assert!(moves < 12, "{moves}");
}

/// A computer that says what it likes.
struct Rude {
    link: MockLink,
    peer: PeerHandle,
}

impl Rude {
    fn dials(room: &mut Room, name: &'static str, whom: &str) -> Self {
        let mut link = room.net.endpoint(name);
        link.connect(room.now, &MockNet::key(whom)).expect("a dial");
        room.run(50);
        let peer = link.poll(room.now).into_iter().find_map(|e| match e {
            LinkEvent::Connected { peer, .. } => Some(peer),
            _ => None,
        });
        Rude { link, peer: peer.unwrap_or(0) }
    }

    fn says(&mut self, room: &mut Room, talk: &Talk) {
        let bytes = encode(talk).expect("bytes");
        self.link.send(room.now, self.peer, &bytes, Delivery::Reliable);
        room.run(50);
    }

    fn hears(&mut self, room: &Room) -> Vec<Talk> {
        self.link
            .poll(room.now)
            .into_iter()
            .filter_map(|e| match e {
                LinkEvent::Received { bytes, .. } => decode(&bytes).ok(),
                _ => None,
            })
            .collect()
    }

    fn greets(&mut self, room: &mut Room, project: &str) {
        let greeting = Greeting { protocol: 1, min_protocol: 1, app_version: String::new(), computer: "x\u{202E}y\n".to_string(), user: String::new(), project: project_hash(project), run: 7 };
        self.says(room, &Talk::Greeting(greeting));
    }
}

#[test]
fn a_stranger_gets_a_greeting_and_nothing_else_and_moves_no_screen() {
    let mut room = Room::of(&["anna"]);
    let mut eve = Rude::dials(&mut room, "eve", "anna");
    eve.greets(&mut room, "azul");
    eve.says(&mut room, &Talk::Yes { own: true });
    eve.says(&mut room, &Talk::Claim { screen: MAIN });
    eve.says(&mut room, &Talk::Show { screen: MAIN, file: "secret.rs".to_string(), page: 0 });
    room.does("anna", |s, now| s.set_here(now, page("src/lib.rs", 4)));
    room.run(500);
    let heard = eve.hears(&room);
    assert!(heard.iter().all(|t| matches!(t, Talk::Greeting(_) | Talk::Ping | Talk::Pong)), "{heard:?}");
    assert!(room.shown("anna").is_empty() && room.members("anna").is_empty());
    assert!(room.at("anna").session.questions().is_empty(), "a yes that nobody asked for is no question");
}

/// Somebody between two computers asks both of them, and has what he needs to know both codes before anybody sees one. If he may give up unseen
/// and ask again, the digits agree one day.
#[test]
fn an_asker_that_gives_up_before_the_digits_are_shown_has_tried_all_the_same() {
    let mut room = Room::of(&["anna"]);
    let anna = MockNet::key("anna");
    let mut numbers = 0;
    for name in ["x1", "x2", "x3", "x4", "x5", "x6"] {
        let mut x = Rude::dials(&mut room, name, "anna");
        x.greets(&mut room, "azul");
        x.says(&mut room, &Talk::Ask { promise: promise_of(&[3; 32], &MockNet::key(name), &anna) });
        let heard = x.hears(&room);
        numbers += heard.iter().filter(|t| matches!(t, Talk::Number { .. })).count();
        assert!(room.at("anna").session.questions().is_empty(), "nobody has seen anything of it");
        x.link.disconnect(x.peer);
        room.run(20);
    }
    assert_eq!(numbers, MAX_TRIES);
    // whom she asks herself is no such try
    room.enter("ben", "azul", Vec::new());
    room.run(100);
    room.join("anna", "ben", Answer::Person, Answer::Person);
    assert_eq!(room.members("anna"), vec!["ben".to_string()]);
}

/// The same with somebody she pressed Join for, who calls himself Ben: one press is one try, and one more for a connection that broke.
#[test]
fn one_press_of_join_makes_no_more_than_two_codes() {
    // (whichever of the two keys is the smaller one)
    for name in ["x1", "x2", "x3", "x4"] {
        let mut room = Room::of(&["anna"]);
        let (anna, key) = (MockNet::key("anna"), MockNet::key(name));
        let (hood, now) = (room.at("anna").hood.clone(), room.now);
        hood.appear(Nearby::from_announcement(&key, &text_of("ben", "azul"), Vec::new()));
        room.at("anna").session.join(now, &key);
        let mut made = 0;
        for _ in 0..12 {
            let mut x = Rude::dials(&mut room, name, "anna");
            x.greets(&mut room, "azul");
            x.says(&mut room, &Talk::Ask { promise: promise_of(&[3; 32], &key, &anna) });
            made += x.hears(&room).iter().filter(|t| matches!(t, Talk::Number { .. } | Talk::Ask { .. })).count();
            x.link.disconnect(x.peer);
            room.run(20);
        }
        // (what he gets when nobody pressed anything is counted by itself)
        assert!(made <= TRIES_PER_PRESS as usize + MAX_TRIES, "{made}");
        assert!(room.at("anna").session.questions().is_empty());
    }
}

/// Eve was joined last week. Today she calls herself Anna: her key is known, her name is not, and the digits are compared again.
#[test]
fn a_known_person_under_another_name_shows_the_digits_again() {
    let mut room = Room::of(&["ben", "eve"]);
    room.join("eve", "ben", Answer::Person, Answer::Person);
    let known = room.at("ben").session.known().to_vec();
    assert_eq!(known[0].name, "eve (eve's computer)");
    for (calls_herself, is_known) in [("eve", true), ("anna", false)] {
        let mut room = Room::of(&[]);
        room.enter("ben", "azul", known.clone());
        room.enter("eve", "azul", Vec::new());
        room.at("eve").session.me = me(calls_herself, "azul");
        room.run(100);
        room.does("eve", |s, now| s.join(now, &MockNet::key("ben")));
        assert_eq!(code_at(&mut room, "ben").map(|c| c.1), Some(is_known), "{calls_herself}");
        // and the other way round: his Join is no yes to the other name
        room.does("ben", |s, now| s.answer(now, &MockNet::key("eve"), Answer::No));
        room.run(DECLINED_MS);
        room.does("ben", |s, now| s.join(now, &MockNet::key("eve")));
        assert_eq!(code_at(&mut room, "ben").is_some(), !is_known, "{calls_herself}");
    }
}

/// The same in one run: she is in, her connection drops, and she comes back as Anna.
#[test]
fn a_person_who_comes_back_under_another_name_is_asked_about_again() {
    let mut room = Room::of(&["ben", "eve"]);
    room.join("eve", "ben", Answer::Person, Answer::Person);
    room.at("eve").session.me = me("anna", "azul");
    let now = room.now;
    room.net.kill_connections(now, "eve");
    room.run(REJOIN_FIRST_MS + 3_000);
    assert!(room.members("ben").is_empty(), "his yes was to eve");
    room.does("eve", |s, now| s.join(now, &MockNet::key("ben")));
    assert_eq!(code_at(&mut room, "ben").map(|c| c.1), Some(false));
    assert_eq!(room.at("ben").session.known()[0].name, "eve (eve's computer)", "and she is kept under the name he said yes to");
}

/// The switch is off, or another folder is open: whoever dials now does not keep it open.
#[test]
fn a_session_that_is_wound_up_takes_nobody_and_is_over_in_time() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Mine, Answer::Mine);
    room.does("anna", |s, _| assert!(!s.is_over(u64::MAX), "it goes on"));
    let started = room.now;
    room.at("anna").session.wind_up(started);
    let mut crowd = Vec::new();
    while !room.nodes[0].session.is_over(room.now) {
        crowd.push(Rude::dials(&mut room, "x", "anna"));
        assert!(room.now <= started + LAST_WORD_MS + 100);
    }
    assert!(room.at("ben").events.iter().any(|e| matches!(e, SessionEvent::Gone(_, Gone::Left))));
    room.run(REJOIN_FIRST_MS * 3);
    assert!(room.members("anna").is_empty() && room.members("ben").is_empty());
}

#[test]
fn a_cancelled_joining_is_none_however_far_it_was() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Person, Answer::Person);
    room.does("anna", |s, now| s.leave(now));
    // she knows him: pressing Join is her yes, and Cancel takes it back also before his number has come
    let (now, ben) = (room.now, MockNet::key("ben"));
    room.at("anna").session.join(now, &ben);
    for wait in [5, 10, 15, 20, 25] {
        room.run(wait);
        let now = room.now;
        room.at("anna").session.answer(now, &ben, Answer::No);
        room.run(100);
        room.does("ben", |s, now| s.answer(now, &MockNet::key("anna"), Answer::Person));
        assert!(room.members("anna").is_empty() && room.members("ben").is_empty(), "{wait}");
        let now = room.now;
        room.at("anna").session.join(now, &ben);
    }
}

#[test]
fn a_member_that_does_not_hold_the_screen_cannot_show_a_page_on_it() {
    let mut room = Room::of(&["anna"]);
    let mut eve = Rude::dials(&mut room, "eve", "anna");
    eve.greets(&mut room, "azul");
    let number = [9u8; 32];
    let (anna, key) = (MockNet::key("anna"), MockNet::key("eve"));
    eve.says(&mut room, &Talk::Ask { promise: promise_of(&number, &key, &anna) });
    eve.says(&mut room, &Talk::Reveal { number });
    let who = match room.at("anna").session.questions().first().cloned() {
        Some(Question::Join { who, .. }) => who,
        other => panic!("{other:?}"),
    };
    assert_eq!(who.computer, "xy", "a name is cleaned of what turns the text around it");
    room.does("anna", |s, now| s.answer(now, &key, Answer::Person));
    eve.says(&mut room, &Talk::Yes { own: true });
    assert_eq!(room.members("anna").len(), 1);
    eve.says(&mut room, &Talk::Show { screen: MAIN, file: "a.rs".to_string(), page: 0 });
    eve.says(&mut room, &Talk::Claim { screen: MAIN });
    eve.says(&mut room, &Talk::Show { screen: MAIN, file: "a.rs".to_string(), page: 1 });
    assert!(room.shown("anna").is_empty(), "asking is not holding");
    // with the yes: as many pages a second as there may be, and no more
    room.does("anna", |s, now| s.answer_claim(now, true));
    for i in 0..60 {
        let bytes = encode(&Talk::Show { screen: MAIN, file: "a.rs".to_string(), page: i }).expect("bytes");
        eve.link.send(room.now, eve.peer, &bytes, Delivery::Reliable);
    }
    room.run(100);
    let shown = room.shown("anna").len();
    assert!((1..=ORDERS_PER_SECOND).contains(&shown), "{shown}");
}

/// A member that offers one board and sends another, sends what nobody asked for, or asks for the same stretch for ever.
#[test]
fn a_member_that_cheats_with_a_board_gets_nothing_in_and_nothing_out_for_ever() {
    let mut room = Room::of(&["anna"]);
    let (anna, key) = (MockNet::key("anna"), MockNet::key("eve"));
    let mut eve = Rude::dials(&mut room, "eve", "anna");
    eve.greets(&mut room, "azul");
    let number = [9u8; 32];
    eve.says(&mut room, &Talk::Ask { promise: promise_of(&number, &key, &anna) });
    eve.says(&mut room, &Talk::Reveal { number });
    room.does("anna", |s, now| s.answer(now, &key, Answer::Person));
    eve.says(&mut room, &Talk::Yes { own: true });
    let offered = vec![1u8; 100];
    let offer = |gift: u32, size: u32| Talk::Offer { gift, name: "x".to_string(), size, hash: hash_of(&offered) };
    // before the yes nothing is taken
    eve.says(&mut room, &offer(1, 100));
    eve.says(&mut room, &Talk::Part { gift: 1, from: 0, bytes: offered.clone() });
    room.does("anna", |s, now| s.answer_gift(now, true));
    // and then something else is sent than was offered
    eve.says(&mut room, &Talk::Part { gift: 1, from: 0, bytes: vec![2u8; 100] });
    assert!(room.at("anna").session.getting().is_none());
    // a size that is none
    eve.says(&mut room, &offer(2, u32::MAX));
    eve.says(&mut room, &offer(3, 0));
    assert!(room.at("anna").session.questions().is_empty());
    assert!(boards(&mut room, "anna").is_empty());
    // Anna hands her one, and she asks for its beginning again and again
    room.does("anna", |s, now| assert_eq!(s.give(now, &key, "mine", vec![3; 5_000_000]), Given::Offered));
    let gift = eve.hears(&room).into_iter().find_map(|t| if let Talk::Offer { gift, .. } = t { Some(gift) } else { None }).expect("an offer");
    let mut parts = 0;
    for _ in 0..20 {
        eve.says(&mut room, &Talk::Want { gift, from: 0 });
        parts += eve.hears(&room).iter().filter(|t| matches!(t, Talk::Part { .. })).count();
    }
    assert!(parts <= crate::limits::GIFT_STRETCH_PARTS, "{parts}");
    assert!(room.at("anna").session.giving().is_none());
}

#[test]
fn another_project_a_broken_promise_and_too_much_talk_end_the_connection() {
    let mut room = Room::of(&["anna"]);
    let mut other = Rude::dials(&mut room, "other", "anna");
    other.greets(&mut room, "another project");
    assert!(other.hears(&room).contains(&Talk::No(Refused::OtherProject)));
    room.run(LAST_WORD_MS);
    assert_eq!(room.net.open_connections(), 0);

    let mut liar = Rude::dials(&mut room, "liar", "anna");
    liar.greets(&mut room, "azul");
    liar.says(&mut room, &Talk::Ask { promise: [1; 32] });
    liar.says(&mut room, &Talk::Reveal { number: [2; 32] });
    assert!(liar.hears(&room).contains(&Talk::No(Refused::Tampered)));
    room.run(LAST_WORD_MS);
    assert!(room.at("anna").session.questions().is_empty());
    assert_eq!(room.net.open_connections(), 0);

    let mut loud = Rude::dials(&mut room, "loud", "anna");
    loud.greets(&mut room, "azul");
    for _ in 0..MAX_STRANGER_FRAMES + 2 {
        loud.says(&mut room, &Talk::Pong);
    }
    assert_eq!(room.net.open_connections(), 0);

    let silent = Rude::dials(&mut room, "silent", "anna");
    room.run(HELLO_TIMEOUT_MS + 1_000);
    assert_eq!(room.net.open_connections(), 0, "who does not greet is not waited for");
    drop(silent);
}

#[test]
fn strangers_are_few_at_a_time_and_an_own_computer_still_gets_in() {
    let mut room = Room::of(&["anna", "ben"]);
    room.join("anna", "ben", Answer::Mine, Answer::Mine);
    let now = room.now;
    room.net.kill_connections(now, "ben");
    room.run(20);
    let mut crowd = Vec::new();
    for name in ["s1", "s2", "s3", "s4", "s5", "s6"] {
        let mut s = Rude::dials(&mut room, name, "anna");
        s.greets(&mut room, "azul");
        crowd.push(s);
    }
    assert!(room.net.open_connections() <= MAX_STRANGERS + 1, "{}", room.net.open_connections());
    room.run(REJOIN_FIRST_MS + 3_000);
    assert_eq!(room.members("anna"), vec!["ben".to_string()]);
}

#[test]
fn what_was_joined_is_kept_to_a_cap_and_a_person_gives_way_before_an_own_computer() {
    let mut room = Room::of(&["anna"]);
    let s = &mut room.at("anna").session;
    let who = |i: usize| Who { id: format!("k{i}"), computer: format!("c{i}"), user: "u".to_string() };
    s.remember(&who(0), TrustGroup::MyDevices);
    for i in 1..=MAX_KNOWN + 3 {
        s.remember(&who(i), TrustGroup::Collaborator);
    }
    assert_eq!(s.known().len(), MAX_KNOWN);
    assert!(s.known().iter().any(|r| r.peer == "k0"));
    // the same computer again, now as an own one: one record, the newest
    s.remember(&who(MAX_KNOWN + 3), TrustGroup::MyDevices);
    assert_eq!(s.known().iter().filter(|r| r.peer == format!("k{}", MAX_KNOWN + 3)).count(), 1);
}
