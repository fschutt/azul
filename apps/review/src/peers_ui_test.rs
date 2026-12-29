//! What the bars, the strip and the settings of a review with others show.

use azul_review_link::{
    advert::{encode as announce, project_hash, Advert},
    discovery::{MockDiscovery, Nearby},
    frame::Role,
    mock::{Knobs, MockNet},
    pairing::SeededEntropy,
    session::{Given, Here, Me, Session},
};

use super::*;
use crate::{companion_io::Loaded, lib_test::{app_with_file, file_named}, peers::Project};

fn nodes(dom: &Dom) -> Vec<&Dom> {
    let mut out = vec![dom];
    for child in dom.children.as_slice() {
        out.extend(nodes(child));
    }
    out
}

fn has(doms: &[Dom], id: &str) -> bool {
    doms.iter().flat_map(nodes).any(|n| n.root.has_id(AzString::from(format!("__azreview_peers-{id}"))))
}

fn texts(doms: &[Dom]) -> Vec<String> {
    doms.iter().flat_map(nodes).filter_map(|n| n.root.node_type.get_text().into_option()).map(|t| t.as_str().to_string()).collect()
}

/// Where Anna's workspace is on their own computer: another person may see its name, not the way to it.
const FOLDER: &str = "/home/anna/work/for-a-customer/parser";

/// This window, and Ben's session on the same network.
struct Pair {
    s: AppState,
    ben: Session<Box<dyn azul_review_link::link::Link>>,
    now: Millis,
    /// The board that came last: its name here, and its document.
    board: Option<(String, Vec<u8>)>,
}

fn at(file: &str, page: u32) -> Vec<Here> {
    vec![Here { id: ScreenId::MAIN, role: Role::Review, file: file.to_string(), page, pages: 9 }]
}

fn pair() -> Pair {
    let net = MockNet::with_knobs(Knobs { latency_ms: 2, discovery: true, close_loses: true, ..Knobs::default() });
    let text = |name: &str, user: &str| announce(&Advert { project: project_hash("p"), name: name.to_string(), user: user.to_string(), role: Some(Role::Review) });
    let (here, there) = (MockDiscovery::new(), MockDiscovery::new());
    here.appear(Nearby::from_announcement(&MockNet::key("ben"), &text("Desk", "Ben"), Vec::new()));
    there.appear(Nearby::from_announcement(&MockNet::key("anna"), &text("Mac", "Anna"), Vec::new()));
    let s = AppState::create(FOLDER.into(), vec![file_named("f.rs")], RefAny::new(0u8), std::path::PathBuf::new());
    {
        let mut g = s.peers.borrow_mut();
        g.apply_loaded(Loaded { text: None, problem: None });
        g.set_enabled(true);
        g.bind_with(Box::new(net.endpoint("anna")), Box::new(here), Box::new(SeededEntropy(3)), Project { workspace: s.workspace, identity: "p".to_string(), user: "Anna".to_string() });
    }
    let me = Me { computer: "Desk".to_string(), user: "Ben".to_string(), app_version: "0.1.0".to_string(), project: project_hash("p") };
    let ben: Session<Box<dyn azul_review_link::link::Link>> = Session::new(Box::new(net.endpoint("ben")), Box::new(there), me, Box::new(SeededEntropy(4)));
    let mut pair = Pair { s, ben, now: 1, board: None };
    pair.run("src/deep/b.rs", 2);
    pair
}

impl Pair {
    fn run(&mut self, file: &str, page: u32) {
        for _ in 0..40 {
            self.now += 5;
            let polled = self.s.peers.borrow_mut().poll_at(self.now, at("a.rs", 0));
            self.board = polled.board.or(self.board.take());
            self.ben.set_here(self.now, at(file, page));
            self.ben.poll(self.now);
        }
    }

    fn act(&mut self, act: &Act) {
        play(&mut self.s.peers.borrow_mut(), self.now, act);
        self.run("src/deep/b.rs", 2);
    }

    fn bars(&self) -> Vec<Dom> {
        bars(&self.s, &RefAny::new(0u8))
    }
}

#[test]
fn a_window_that_reviews_alone_shows_nothing_of_it() {
    let s = app_with_file();
    assert!(bars(&s, &RefAny::new(0u8)).is_empty());
}

#[test]
fn the_bars_ask_one_thing_at_a_time_and_the_strip_says_who_is_there() {
    let _words = crate::l10n::in_english();
    let mut p = pair();
    let ben = MockNet::key("ben");
    let shown = p.bars();
    assert_eq!(shown.len(), 1);
    assert!(texts(&shown).contains(&"Ben (Desk) is also reviewing this project.".to_string()), "{:?}", texts(&shown));
    assert!(has(&shown, "join") && has(&shown, "not-now") && !has(&shown, "strip"));
    // "Not now": no bar, and he is in the settings for who wants him after all
    let settings = |p: &Pair| vec![settings_section(&p.s, &RefAny::new(0u8)).content];
    p.act(&Act::NotNow(ben.clone()));
    assert!(p.bars().is_empty() && has(&settings(&p), "join-0"));

    p.act(&Act::Join(ben.clone()));
    let shown = p.bars();
    assert!(has(&shown, "code") && has(&shown, "mine") && has(&shown, "person") && has(&shown, "no") && !has(&shown, "join"));

    p.act(&Act::Answer(ben.clone(), Answer::Mine));
    let shown = p.bars();
    assert!(has(&shown, "bar-waiting") && has(&shown, "code") && has(&shown, "cancel"), "the code stays for the one who still looks at it");

    let now = p.now;
    p.ben.answer(now, &MockNet::key("anna"), Answer::Mine);
    p.run("src/deep/b.rs", 2);
    let shown = p.bars();
    assert!(texts(&shown).contains(&"Ben \u{b7} b.rs, page 3".to_string()), "{:?}", texts(&shown));
    for key in ["go", "follow", "show", "drive", "leave"] {
        assert!(has(&shown, key), "{key}");
    }

    p.act(&Act::Drive(ben.clone()));
    let shown = p.bars();
    assert!(has(&shown, "release") && !has(&shown, "drive"), "{:?}", texts(&shown));
    assert!(texts(&shown).contains(&"You control Ben (Desk)".to_string()));
    p.act(&Act::Release);
    p.act(&Act::Follow(Some(ben.clone())));
    assert!(has(&p.bars(), "unfollow"));

    // Ben drives this screen: the bar says so above everything else, and gives it back
    let now = p.now;
    p.ben.claim(now, &MockNet::key("anna"), ScreenId::MAIN);
    p.run("src/deep/b.rs", 2);
    let shown = p.bars();
    assert!(texts(&shown)[0].contains("Ben (Desk) controls this screen"), "{:?}", texts(&shown));
    assert!(has(&shown, "take-back"));
    p.act(&Act::TakeBack);
    assert!(!has(&p.bars(), "take-back"));

    p.act(&Act::Leave);
    assert!(!has(&p.bars(), "leave"));
}

#[test]
fn a_person_is_asked_for_and_gets_a_screen_only_with_a_yes() {
    let _words = crate::l10n::in_english();
    let mut p = pair();
    let (anna, ben) = (MockNet::key("anna"), MockNet::key("ben"));
    let now = p.now;
    p.ben.join(now, &anna);
    p.run("b.rs", 0);
    p.act(&Act::Answer(ben, Answer::Person));
    let now = p.now;
    p.ben.answer(now, &anna, Answer::Person);
    p.run("b.rs", 0);
    assert!(!has(&p.bars(), "show"), "a page is not put on another person's screen without a yes");
    let now = p.now;
    p.ben.claim(now, &anna, ScreenId::MAIN);
    p.run("b.rs", 0);
    let shown = p.bars();
    assert!(has(&shown, "claim-yes") && has(&shown, "claim-no") && !has(&shown, "take-back"));
    p.act(&Act::Claim(false));
    assert!(!has(&p.bars(), "claim-yes") && !has(&p.bars(), "take-back"));
}

/// A board is handed over as a copy: it is asked about with its name and its size, and comes in under a name that says whose it is.
#[test]
fn a_board_goes_out_when_there_is_one_and_comes_in_as_a_copy_with_its_sender_in_the_name() {
    use crate::{
        whiteboard::{CutoutDraft, Source, LIMITS},
        whiteboard_azboard::{document, Pictures},
        whiteboard_geom::{Pt, Size},
    };
    let _words = crate::l10n::in_english();
    let mut p = pair();
    let (anna, ben) = (MockNet::key("anna"), MockNet::key("ben"));
    p.act(&Act::Join(ben.clone()));
    p.act(&Act::Answer(ben.clone(), Answer::Person));
    let now = p.now;
    p.ben.answer(now, &anna, Answer::Person);
    p.run("b.rs", 0);
    assert!(!has(&p.bars(), "send-board"), "an empty board is nothing to send");
    assert!(crate::whiteboard_plug::board_to_send(&p.s).is_none());
    let source = Source { rev: String::new(), sha256: String::new(), file: "a.rs".to_string(), page: 0, first_line: 1, last_line: 2, shape: Vec::new(), file_hash: 1, range_hash: 2, lines: vec!["fn a() {}".to_string()] };
    p.s.wb.get_mut().panel.wb.board.add_cutout(CutoutDraft::pending(Pt::new(0.0, 0.0), Size::new(90.0, 90.0), source)).expect("room");
    assert!(has(&p.bars(), "send-board"));
    let (name, request) = crate::whiteboard_plug::board_to_send(&p.s).expect("a board");
    let bytes = document(&request.data, &request.meta, &Pictures::Embedded).text.into_bytes();
    let sent = String::from_utf8_lossy(&bytes).into_owned();
    assert!(sent.contains("\"parser\""), "the name of the folder is in it: {sent}");
    assert!(!sent.contains("/home/anna") && !sent.contains("for-a-customer"), "nothing says where the folder is: {sent}");

    // the same document comes from Ben
    let now = p.now;
    assert_eq!(p.ben.give(now, &anna, "Parser", bytes.clone()), Given::Offered);
    p.run("b.rs", 0);
    let shown = p.bars();
    assert!(has(&shown, "board-yes") && has(&shown, "board-no"));
    assert!(texts(&shown).contains(&"Ben (Desk) sends the board \u{201c}Parser\u{201d} (0.1 MB).".to_string()), "{:?}", texts(&shown));
    assert!(p.board.is_none());
    p.act(&Act::TakeBoard(true));
    let (called, came) = p.board.take().expect("it came");
    assert_eq!((called.as_str(), came == bytes), ("Parser (Ben (Desk))", true));
    let loaded = crate::whiteboard_archive::read_sent(&called, &came, &LIMITS).expect("a board");
    assert_eq!((loaded.meta.board_name.as_str(), loaded.data.items.len()), ("Parser (Ben (Desk))", 1));
    assert!(crate::whiteboard_archive::read_sent("x", b"{\"format\":", &LIMITS).is_err() && !name.is_empty());

    // one of this side is offered, taken back, and offered again: the strip says so
    let now = p.now;
    p.s.peers.borrow_mut().with_room(|room, _| assert_eq!(room.give(now, &ben, "mine", bytes.clone()), Given::Offered));
    p.run("b.rs", 0);
    assert!(has(&p.bars(), "board-going") && has(&p.bars(), "board-stop") && !has(&p.bars(), "send-board"));
    p.act(&Act::StopBoard);
    assert!(has(&p.bars(), "send-board") && !has(&p.bars(), "board-going"));
}

#[test]
fn the_settings_say_who_was_joined_and_forget_them() {
    let _words = crate::l10n::in_english();
    let mut p = pair();
    let (anna, ben) = (MockNet::key("anna"), MockNet::key("ben"));
    p.act(&Act::Join(ben.clone()));
    p.act(&Act::Answer(ben.clone(), Answer::Person));
    let now = p.now;
    p.ben.answer(now, &anna, Answer::Person);
    p.run("b.rs", 0);
    let page = |p: &Pair| {
        let section = settings_section(&p.s, &RefAny::new(0u8));
        assert_eq!((section.category, section.title.as_str()), (CATEGORY, "Review together"));
        vec![section.content]
    };
    let shown = page(&p);
    assert!(texts(&shown).iter().any(|t| t == "1 other computer") && texts(&shown).iter().any(|t| t == "another person"), "{:?}", texts(&shown));
    assert!(has(&shown, "forget-0"));
    p.act(&Act::Forget(ben));
    assert!(p.s.peers.borrow().stored.known.is_empty(), "at once: the next look may be none");
    assert!(!has(&page(&p), "forget-0"));
    assert!(p.s.peers.borrow().room().is_some_and(|r| r.members().is_empty()), "who is forgotten is not in the session");
}
