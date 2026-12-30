//! A direct call on this side: the safety words of the prompt (CRYPTO-43d), a caller with another
//! version of AzMeet, and the people whom somebody in the call wants to bring in.

use super::*;
use crate::reachable::reachable_test::{at, no_network, BEN, CARL, DORA};
use crate::relays::relays_test::{address, relay, until_reached, was_reached, without_ip_addresses};

/// A window of Ada's. Nothing it says goes anywhere, and its own endpoint id is empty.
fn ada() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(no_network());
    s
}

/// A connection of Ben that said nothing yet.
fn knocked() -> MeetState {
    let mut s = ada();
    s.direct.knocks.push(knock(7, BEN));
    s
}

/// The connection `handle` of `id`, which said nothing yet.
fn knock(handle: u64, id: &str) -> Knock {
    Knock { handle, id: id.to_string(), since_ms: 0, joins_as: None }
}

fn hello() -> DirectMsg {
    DirectMsg::Hello { name: "Ben".into(), ticket: BEN.into() }
}

#[test]
fn the_prompt_shows_sixteen_words_in_blocks_of_four() {
    let mut s = knocked();
    assert!(on_message(&mut s, 7, hello()), "a prompt: the window changes");
    let call = s.direct.incoming.clone().expect("the prompt of the call");
    assert_eq!(call.words, direct::safety_words("", BEN));
    assert_eq!(call.words.split(' ').count(), 16, "{}", call.words);
    let view = incoming_view(&s).expect("the prompt");
    assert_eq!((view.comes, view.question), (ui::Comes::Calls, Question::Call(7)));
    assert_eq!(view.words.split(' ').count(), 4, "four blocks: {}", view.words);
    assert_eq!(view.words.replace(code_blocks::NO_BREAK, " "), call.words);
}

/// Somebody between Ada and Ben says to both "I show four words only": he finds keys that give both the same four in a second.
#[test]
fn whoever_shows_fewer_words_gets_no_call() {
    let _words = crate::l10n::in_english();
    for json in [r#"{"t":"hello","name":"Ben","ticket":"t"}"#, r#"{"t":"hello","name":"Ben","ticket":"t","safety":0}"#] {
        let mut s = knocked();
        let mut bytes = vec![direct::KIND_DIRECT, 1];
        bytes.extend_from_slice(json.as_bytes());
        assert_eq!(direct::decode(&bytes), direct::Decoded::OtherVersion);
        assert!(on_not_understood(&mut s, 7));
        assert!(s.direct.incoming.is_none() && s.direct.knocks.is_empty(), "nobody is asked to read four words");
        assert!(t_text(&s.direct.note).contains("different version"), "{}", t_text(&s.direct.note));
    }
    // The same from the one who is called: the call this side makes ends.
    let mut s = MeetState::new("Ada", make_kit());
    s.direct.outgoing = Some(Outgoing {
        who: at(BEN),
        handle: Some(3),
        words: direct::safety_words("", BEN),
        since_ms: 0,
        accepted_meanwhile: Vec::new(),
    });
    assert!(on_not_understood(&mut s, 3));
    assert!(s.direct.outgoing.is_none() && !s.direct.in_call && s.direct.people.is_empty());
}

#[test]
fn while_a_call_rings_the_sixteen_words_show() {
    let _words = crate::l10n::in_english();
    let out = Outgoing {
        who: at(BEN),
        handle: Some(3),
        words: direct::safety_words("", BEN),
        since_ms: 0,
        accepted_meanwhile: Vec::new(),
    };
    let text = ringing_text(&out).replace(code_blocks::NO_BREAK, " ");
    assert!(text.starts_with("Ringing. Safety words: ") && text.contains(&out.words), "{text}");
}

/// An endpoint of its own on this computer: no relay, no search in the network.
fn quiet_endpoint() -> IrohEndpoint {
    let config = IrohConfig::create(ALPN).with_relay_mode(IrohRelayMode::Disabled).with_local_discovery(false);
    let endpoint = IrohEndpoint::bind(config);
    assert!(endpoint.is_bound());
    endpoint
}

/// Carl has Ada's address and connects to her while she calls Ben: he gets no hello, and no words of his are read out as Ben's.
#[test]
fn while_ada_calls_ben_by_his_ticket_carl_is_not_taken_for_him() {
    let _words = crate::l10n::in_english();
    let ben = quiet_endpoint();
    let ben_id = ben.endpoint_id().as_str().to_string();
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(quiet_endpoint());
    s.direct.call_text = ben.ticket().as_str().to_string();
    assert_ne!(s.direct.call_text, ben_id, "a ticket");
    assert_eq!(dial(&mut s), Update::RefreshDom);

    assert_eq!(on_connected(&mut s, 1, CARL), Some(false));
    let out = s.direct.outgoing.as_ref().expect("the call to Ben goes on");
    assert_eq!((out.handle, out.who.id(), out.words.as_str()), (None, ben_id.as_str(), ""));

    assert_eq!(on_connected(&mut s, 2, &ben_id), Some(true));
    let out = s.direct.outgoing.as_ref().expect("it rings at Ben's");
    assert_eq!((out.handle, out.words.clone()), (Some(2), direct::safety_words(&own_id(&s), &ben_id)));
}

#[test]
fn an_address_that_names_nobody_or_this_computer_is_not_called() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(quiet_endpoint());
    for (address, says) in [(own_ticket(&s), "azmeet-direct-yourself"), (own_id(&s), "azmeet-direct-yourself"), ("Ben".to_string(), "azmeet-direct-cannot-dial")] {
        s.direct.call_text = address;
        assert_eq!(dial(&mut s), Update::RefreshDom);
        assert_eq!(t_text(&s.direct.note), t(says));
        assert!(s.direct.outgoing.is_none());
    }
}

/// Ben says that his address is Carl's: "Call" next to his name would call Carl from then on.
#[test]
fn an_address_that_names_somebody_else_is_not_kept_as_bens() {
    let _words = crate::l10n::in_english();
    let (ben, carl) = (quiet_endpoint(), quiet_endpoint());
    let ben_id = ben.endpoint_id().as_str().to_string();
    let bens = ben.ticket().as_str().to_string();
    let carls = carl.ticket().as_str().to_string();
    for (says, kept) in [(&carls, &ben_id), (&bens, &bens), (&String::new(), &ben_id)] {
        // he calls
        let mut s = MeetState::new("Ada", make_kit());
        s.endpoint = Some(quiet_endpoint());
        s.direct.knocks.push(knock(7, &ben_id));
        assert!(on_message(&mut s, 7, DirectMsg::Hello { name: "Ben".into(), ticket: says.clone() }));
        assert_eq!(s.direct.incoming.as_ref().map(|call| call.who.address()), Some(kept.as_str()));
        // he is called
        let mut s = MeetState::new("Ada", make_kit());
        s.endpoint = Some(quiet_endpoint());
        s.direct.outgoing = Some(Outgoing {
            who: at(&ben_id),
            handle: Some(1),
            words: String::new(),
            since_ms: 0,
            accepted_meanwhile: Vec::new(),
        });
        assert!(on_message(&mut s, 1, DirectMsg::Accept { name: "Ben".into(), ticket: says.clone() }));
        assert_eq!(s.direct.recents.first().map(|call| &call.address), Some(kept));
        assert_eq!(s.direct.people.first().map(|(_, person)| person.who.address()), Some(kept.as_str()));
    }
}

/// Without a relay nobody can be reached without an IP address: the screen shows no address then, and says why.
#[test]
fn the_screen_says_how_far_the_address_reaches() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(quiet_endpoint());
    s.direct.form = AddressForm::WithoutAddresses;
    assert_eq!(view(&s).address, direct::OwnAddress { text: String::new(), reach: direct::Reach::RelayAwaited });
    s.room = Some(RoomSession::new(String::new(), Relay::Off));
    assert_eq!(view(&s).address, direct::OwnAddress { text: String::new(), reach: direct::Reach::NoRelay });
    assert_eq!(view(&s).form_fixed, None, "the other form is there to choose");
    s.direct.form = AddressForm::WithAddresses;
    assert_eq!(view(&s).form_fixed, Some("azmeet-direct-needs-relay"));
    // (which addresses the ticket holds may change from one moment to the next)
    let shown = view(&s).address;
    assert!(shown.reach == direct::Reach::Direct && shown.text != own_id(&s), "{shown:?}");
}

/// A relay that never answers (the discard port): binding does not wait for it.
const SILENT_RELAY: &str = "http://127.0.0.1:9";

/// Ada's window with the relay `relay` and an endpoint, as when she opens the direct-call screen.
fn with_relay(relay: Relay) -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), relay));
    assert!(ensure_endpoint(&mut s, false));
    s
}

/// How many addresses `ticket` has besides the endpoint id: of the relay and of the computer. A ticket is "endpoint" and, in base32,
/// a zero, the 32 bytes of the id, the number of addresses, the addresses.
fn addresses_in(ticket: &str) -> u8 {
    let letters = ticket.strip_prefix("endpoint").expect("a ticket");
    let mut bits = letters.bytes().flat_map(|letter| {
        let five = match letter {
            b'a'..=b'z' => letter - b'a',
            _ => letter - b'2' + 26,
        };
        (0..5).rev().map(move |bit| five >> bit & 1)
    });
    let mut bytes = std::iter::from_fn(|| Some(bits.by_ref().take(8).fold(0u8, |byte, bit| byte << 1 | bit)));
    bytes.nth(33).expect("the number of addresses")
}

/// Waits until `endpoint` has found the IP addresses of this computer.
fn until_it_tells_its_addresses(endpoint: &IrohEndpoint) {
    // (at the latest its loopback address; a minute of looking is a computer without a network at all)
    let found = (0..3_000).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        addresses_in(endpoint.ticket().as_str()) > 0
    });
    assert!(found, "{}", endpoint.ticket().as_str());
}

/// "Without IP addresses" is about the whole endpoint: whoever Ada calls, whoever calls her, whom they bring in and the meeting server
/// get the ticket of it, and a connection tells the other side the same addresses.
#[test]
fn without_ip_addresses_there_is_none_that_anybody_could_get() {
    let _words = crate::l10n::in_english();
    let mut s = with_relay(Relay::Custom(SILENT_RELAY.to_string()));
    until_it_tells_its_addresses(s.endpoint.as_ref().expect("bound"));
    let before = own_id(&s);
    choose_form(&mut s, AddressForm::WithoutAddresses);
    assert!(s.endpoint.is_some() && own_id(&s) != before, "another endpoint");
    assert!(kit_prefs(&s.kit).relays_only, "also after a restart");
    // As much time as another endpoint takes to find them: this one still has none, for no call and on no page.
    until_it_tells_its_addresses(&IrohEndpoint::bind(IrohConfig::create(ALPN).with_relay_mode(IrohRelayMode::Disabled).with_local_discovery(false)));
    assert_eq!(addresses_in(&own_ticket(&s)), 0);
    assert_eq!(own_address(&s).text, "", "the relay is not reached: there is no address yet");
}

/// The endpoint made anew ends every connection of the one before.
#[test]
fn the_form_does_not_change_while_a_connection_is_open() {
    let _words = crate::l10n::in_english();
    let mut s = with_relay(Relay::Custom(SILENT_RELAY.to_string()));
    let before = own_id(&s);
    s.direct.knocks.push(knock(7, BEN));
    on_message(&mut s, 7, hello());
    assert_eq!(view(&s).form_fixed, Some("azmeet-direct-form-in-use"), "Ben calls");
    choose_form(&mut s, AddressForm::WithoutAddresses);
    assert_eq!((s.direct.form, own_id(&s)), (AddressForm::WithAddresses, before));
    assert!(s.direct.incoming.is_some() && !kit_prefs(&s.kit).relays_only);
}

/// The choice is there from the last time, and AzMeet runs without a relay now: an endpoint with IP addresses would break it.
#[test]
fn without_ip_addresses_and_without_a_relay_nothing_is_bound() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(RoomSession::new(String::new(), Relay::Off));
    s.direct.form = AddressForm::WithoutAddresses;
    assert!(!ensure_endpoint(&mut s, true) && s.endpoint.is_none());
    assert_eq!(t_text(&s.notice), t("azmeet-direct-needs-relay"));
    // a bare id is found on the local network, where this endpoint is not
    let mut s = with_relay(Relay::Custom(SILENT_RELAY.to_string()));
    s.direct.form = AddressForm::WithoutAddresses;
    s.direct.call_text = BEN.to_string();
    assert_eq!(dial(&mut s), Update::RefreshDom);
    assert!(s.direct.outgoing.is_none());
    assert_eq!(t_text(&s.direct.note), t("azmeet-direct-address-needs-relay"));
}

/// The relay is known only after the screen opened: the address on it is the one without the relay until the window changes.
#[test]
fn an_address_that_changes_while_the_screen_shows_it_is_shown_anew() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    let mut room = RoomSession::new(String::new(), Relay::Default);
    room.ticket = "the ticket from before the relay was known".to_string();
    s.room = Some(room);
    s.endpoint = Some(quiet_endpoint());
    (s.direct.open, s.direct.copied) = (true, true);
    let ticket = refresh_ticket(&mut s);
    assert_eq!(ticket, OwnTicket::Changed);
    assert!(on_own_ticket(&mut s, ticket) && !s.direct.copied);
    assert!(!on_own_ticket(&mut s, OwnTicket::AsBefore));
}

/// Ada is in a call with Ben, on connection 2.
fn in_a_call_with_ben() -> MeetState {
    let mut s = ada();
    s.direct.in_call = true;
    s.direct.people.push((2, Person { who: at(BEN), name: "Ben".into() }));
    s.remotes.push(Remote::new(2, BEN.to_string()));
    s
}

fn carl() -> RosterPeer {
    RosterPeer { id: CARL.to_string(), name: "Carl".into(), ticket: CARL.into() }
}

/// The person over there lets Ada in, and this is their name. (Their ticket is not in the tests that are about the name.)
fn joins(name: &str) -> DirectMsg {
    DirectMsg::Joins { name: name.into(), ticket: String::new() }
}

/// Carl is in the call too, on connection 5, and calls himself `name`.
fn carl_comes_in_as(s: &mut MeetState, name: &str) {
    on_message(s, 2, DirectMsg::Expect { peer: carl() });
    on_connected(s, 5, CARL);
    on_message(s, 5, joins(name));
    let_in(s, CARL);
    assert!(s.direct.in_call_with(5));
}

#[test]
fn whom_ben_brings_in_hears_nothing_before_ada_said_yes() {
    let mut s = in_a_call_with_ben();
    let peer = RosterPeer { name: "Carl\u{1b}[2J".into(), ..carl() };
    assert!(on_message(&mut s, 2, DirectMsg::Expect { peer }), "the dialog asks");
    assert_eq!(on_connected(&mut s, 5, CARL), Some(false));
    assert!(!s.direct.in_call_with(5), "his connection alone opens no door");
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2], "nothing is sent to him, nothing of his is played");
    let view = incoming_view(&s).expect("the question");
    assert_eq!(view.comes, ui::Comes::BroughtBy("Ben".into()));
    assert!(!view.name.contains('\u{1b}'), "{:?}", view.name);
    assert_eq!(view.words.replace(code_blocks::NO_BREAK, " "), direct::safety_words("", CARL));
    // his person says yes, Ada did not yet
    assert!(on_message(&mut s, 5, joins("Carl")));
    assert!(!s.direct.in_call_with(5) && s.remotes.len() == 1 && incoming_view(&s).is_some());
    // yes
    let_in(&mut s, CARL);
    assert!(s.direct.in_call_with(5) && s.pending.is_empty() && incoming_view(&s).is_none());
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2, 5]);
}

/// Ben says that Carl wants to come in, and it is Dora: Ada would talk to "Carl" for the whole call.
#[test]
fn the_name_that_somebody_says_counts_and_not_the_one_ben_gives_them() {
    let _words = crate::l10n::in_english();
    let dora = || RosterPeer { id: DORA.into(), name: "Carl".into(), ticket: DORA.into() };
    // she says it before Ada answers: the question has it
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: dora() });
    assert_eq!(incoming_view(&s).map(|view| view.name).as_deref(), Some("Carl"));
    on_connected(&mut s, 5, DORA);
    assert!(on_message(&mut s, 5, joins("Dora")), "the window changes");
    assert_eq!(incoming_view(&s).map(|view| view.name).as_deref(), Some("Dora"));
    // (the name in a question does not change any more while Ada reads it)
    on_message(&mut s, 5, joins("Carl"));
    assert_eq!(incoming_view(&s).map(|view| view.name).as_deref(), Some("Dora"));
    let_in(&mut s, DORA);
    assert_eq!(remote_name(&s, DORA), "Dora");
}

/// Ada says yes to Carl, and it is Dora who comes: the yes was not for her.
#[test]
fn a_yes_to_one_name_lets_in_nobody_with_another() {
    let _words = crate::l10n::in_english();
    let dora = || RosterPeer { id: DORA.into(), name: "Carl".into(), ticket: DORA.into() };
    // she dials, and is dialed
    for brought in [DirectMsg::Expect { peer: dora() }, DirectMsg::Roster { peers: vec![dora()] }] {
        let mut s = in_a_call_with_ben();
        on_message(&mut s, 2, brought);
        let_in(&mut s, DORA);
        on_connected(&mut s, 5, DORA);
        assert!(on_message(&mut s, 5, joins("Dora")), "the window changes");
        assert!(!s.direct.in_call_with(5) && s.remotes.len() == 1, "nothing is sent to her, nothing of hers is played");
        assert_eq!(incoming_view(&s).map(|view| view.name).as_deref(), Some("Dora"));
        let_in(&mut s, DORA);
        assert!(s.direct.in_call_with(5) && remote_name(&s, DORA) == "Dora");
        assert!(t_text(&s.notice).starts_with("Dora"), "{}", t_text(&s.notice));
    }
    // her name comes while Ada is about to click on the question about Carl
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: dora() });
    on_connected(&mut s, 5, DORA);
    on_message(&mut s, 5, joins("Dora"));
    admit(&mut s, DORA, "Carl");
    assert!(!s.direct.in_call_with(5) && incoming_view(&s).is_some());
    admit(&mut s, DORA, "Dora");
    assert!(s.direct.in_call_with(5));
}

/// Ada comes into Ben's call with Carl: she dials Carl, and his computer asks him about her first.
#[test]
fn who_dials_waits_for_the_yes_of_the_other_side_too() {
    let _words = crate::l10n::in_english();
    let mut s = in_a_call_with_ben();
    s.room = Some(RoomSession::new(String::new(), Relay::Default));
    assert!(on_message(&mut s, 2, DirectMsg::Roster { peers: vec![carl()] }));
    let_in(&mut s, CARL);
    assert!(on_connected(&mut s, 5, CARL).is_some());
    assert!(!s.direct.in_call_with(5) && s.remotes.len() == 1, "nobody is in the call by Ben's word");
    let last = people(&s).pop().expect("a row");
    assert_eq!((last.status, last.words, last.presence.is_none()), (t("azmeet-status-waiting"), None, true));
    assert!(on_message(&mut s, 5, joins("Carl")));
    assert!(s.direct.in_call_with(5) && s.pending.is_empty() && people(&s).len() == 3);
    // he says no: his connection ends, and with it the row
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Roster { peers: vec![carl()] });
    let_in(&mut s, CARL);
    on_connected(&mut s, 5, CARL);
    assert!(on_disconnected(&mut s, 5) && awaited(&s).is_empty());
}

/// Sixteen words are between two people. The words with Ben say nothing about Carl.
#[test]
fn everybody_in_the_call_has_words_of_their_own() {
    let _words = crate::l10n::in_english();
    let mut s = in_a_call_with_ben();
    s.room = Some(RoomSession::new(String::new(), Relay::Default));
    carl_comes_in_as(&mut s, "Carl");
    let shown: Vec<(String, Option<String>)> = people(&s).into_iter().map(|row| (row.name, row.words.map(|w| w.replace(code_blocks::NO_BREAK, " ")))).collect();
    let words = |id: &str| Some(direct::safety_words("", id));
    assert_eq!(shown, [("Ada".to_string(), None), ("Ben".to_string(), words(BEN)), ("Carl".to_string(), words(CARL))]);
    assert_ne!(words(BEN), words(CARL));
    // and the line that says that he came in has his
    assert!(t_text(&s.notice).replace(code_blocks::NO_BREAK, " ").contains(&direct::safety_words("", CARL)));
}

/// Everybody chooses their own name, also one that somebody else has.
#[test]
fn two_with_the_same_name_are_shown_with_a_part_of_their_id() {
    let with_id = |name: &str, id: &str| format!("{name} ({})", &id[..10]);
    let mut s = in_a_call_with_ben();
    carl_comes_in_as(&mut s, "ben");
    assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), (with_id("Ben", BEN), with_id("ben", CARL)));
    // Ben's id behind the name makes nobody Ben
    let mut s = in_a_call_with_ben();
    carl_comes_in_as(&mut s, &with_id("Ben", BEN));
    assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), (with_id("Ben", BEN), with_id(&with_id("Ben", BEN), CARL)));
    // nor does it make somebody who is not here a second one: an id at the end is the real one, whatever stands before it
    for name in ["Dora (1398f62c6d)", "Dora \u{2768}1398f62c6d\u{2769}", "\u{3164}"] {
        let mut s = in_a_call_with_ben();
        carl_comes_in_as(&mut s, name);
        assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), ("Ben".to_string(), with_id(name, CARL)));
    }
    // letters that look like those of Ben
    let mut s = in_a_call_with_ben();
    carl_comes_in_as(&mut s, "Веn");
    assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), (with_id("Ben", BEN), with_id("Веn", CARL)));
    // this side's own name
    let mut s = in_a_call_with_ben();
    carl_comes_in_as(&mut s, "Ada");
    assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), ("Ben".to_string(), with_id("Ada", CARL)));
    // in the question already, and for whoever calls
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: RosterPeer { name: "Ben".into(), ..carl() } });
    let view = incoming_view(&s).expect("the question");
    assert_eq!((view.name, view.comes), (with_id("Ben", CARL), ui::Comes::BroughtBy(with_id("Ben", BEN))));
    let mut s = in_a_call_with_ben();
    s.direct.knocks.push(knock(7, CARL));
    assert!(on_message(&mut s, 7, DirectMsg::Hello { name: "Ben".into(), ticket: CARL.into() }));
    assert_eq!(incoming_view(&s).map(|view| view.name), Some(with_id("Ben", CARL)));
}

/// The person with endpoint id `id` takes the call that Ada makes to them, on connection `handle`, and calls themselves `name`.
fn takes_the_call(s: &mut MeetState, handle: u64, id: &str, name: &str) {
    s.direct.outgoing = Some(Outgoing {
        who: at(id),
        handle: Some(handle),
        words: String::new(),
        since_ms: 0,
        accepted_meanwhile: Vec::new(),
    });
    assert!(on_message(s, handle, DirectMsg::Accept { name: name.into(), ticket: id.into() }));
    assert!(s.direct.in_call_with(handle));
}

/// The names in the list of recent calls, after the call and after AzMeet was closed.
fn recent_names(s: &mut MeetState) -> Vec<String> {
    s.direct.end_call();
    s.direct.recents = direct::recents_from_text(&direct::recents_to_text(&s.direct.recents));
    view(s).recents.into_iter().map(|call| call.name).collect()
}

/// Carl calls himself Ben. In the call he stands with his id, and so he does where Ada can call him again.
#[test]
fn a_recent_call_has_the_id_that_stood_behind_the_name_in_the_call() {
    let _words = crate::l10n::in_english();
    // Ben is in the call when Carl comes into it
    let mut s = in_a_call_with_ben();
    takes_the_call(&mut s, 5, CARL, "Ben");
    assert_eq!(remote_name(&s, CARL), direct::with_id("Ben", CARL));
    assert_eq!(recent_names(&mut s), [direct::with_id("Ben", CARL)]);
    // Ben was called first, and stands with his id from the moment on when the other one comes
    let mut s = ada();
    takes_the_call(&mut s, 2, BEN, "Ben");
    assert_eq!(view(&s).recents.first().map(|call| call.name.as_str()), Some("Ben"));
    takes_the_call(&mut s, 5, CARL, "Веn");
    assert_eq!(recent_names(&mut s), [direct::with_id("Веn", CARL), direct::with_id("Ben", BEN)]);
    // the same when Ben brings him in
    let mut s = ada();
    takes_the_call(&mut s, 2, BEN, "Ben");
    carl_comes_in_as(&mut s, "ben");
    assert_eq!(recent_names(&mut s), [direct::with_id("Ben", BEN)]);
    // Ada has another name by the time she reads the list: what stood there stays
    let mut s = ada();
    takes_the_call(&mut s, 5, CARL, "Ada");
    s.name = "Dora".to_string();
    assert_eq!(recent_names(&mut s), [direct::with_id("Ada", CARL)]);
    let mut s = ada();
    takes_the_call(&mut s, 5, CARL, "Carl");
    s.name = "Carl".to_string();
    assert_eq!(recent_names(&mut s), ["Carl"]);
}

/// Two people are called Carl, and Ada spoke with each of them alone. "Call again" stands beside both.
#[test]
fn two_people_with_one_name_stand_with_their_ids_among_the_recent_calls() {
    let _words = crate::l10n::in_english();
    for (one, other) in [("Carl", "Carl"), ("Carl", "C\u{430}rl"), (chatroom::GUEST, chatroom::GUEST)] {
        let mut s = ada();
        takes_the_call(&mut s, 2, BEN, one);
        assert_eq!(recent_names(&mut s), [one]);
        takes_the_call(&mut s, 5, CARL, other);
        assert_eq!(remote_name(&s, CARL), other, "nobody else in the call has the name");
        assert_eq!(recent_names(&mut s), [direct::with_id(other, CARL), direct::with_id(one, BEN)]);
        // it stays so when only one of them is left
        s.direct.recents.remove(0);
        assert_eq!(recent_names(&mut s), [direct::with_id(one, BEN)]);
    }
    // one person at two addresses is one
    let mut s = ada();
    takes_the_call(&mut s, 2, BEN, "Carl");
    recent_names(&mut s);
    s.direct.recents[0].address = address(BEN, &["https://relay.example.com/"]);
    takes_the_call(&mut s, 5, BEN, "Carl");
    assert_eq!(recent_names(&mut s), ["Carl", "Carl"]);
    // and then the other one calls: all three have to be told apart
    takes_the_call(&mut s, 6, CARL, "Carl");
    assert_eq!(recent_names(&mut s), [CARL, BEN, BEN].map(|id| direct::with_id("Carl", id)));
}

/// Ada is asked about nobody who is in the call already: a second yes put them in it twice, or left a row that waits for ever.
#[test]
fn whoever_is_in_the_call_is_not_asked_about_again() {
    let _words = crate::l10n::in_english();
    // Ben says hello once more
    let mut s = in_a_call_with_ben();
    assert!(!on_message(&mut s, 2, hello()));
    assert!(incoming_view(&s).is_none() && s.direct.in_call_with(2));
    // Carl calls Ada while Ben brings him in, on the connection that waits or on another one, and she takes the call
    for handle in [5, 6] {
        let mut s = in_a_call_with_ben();
        on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
        on_connected(&mut s, 5, CARL);
        start_call(&mut s, handle, Person { who: at(CARL), name: "Carl".into() }, String::new());
        assert!(incoming_view(&s).is_none() && awaited(&s).is_empty() && s.pending.is_empty());
        assert_eq!(s.direct.people.iter().map(|(handle, _)| *handle).collect::<Vec<_>>(), [2, handle]);
        assert!(!on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }), "he is in the call");
    }
}

/// An accent and another alphabet are no trick. Only a second one with the name makes AzMeet show an id.
#[test]
fn a_name_with_an_accent_or_in_cyrillic_letters_stands_alone() {
    for name in ["Zo\u{eb}", "Zoe\u{308}", "Иван", "J\u{fc}rgen", "Ju\u{308}rgen", "Андрей", "田中"] {
        let mut s = in_a_call_with_ben();
        carl_comes_in_as(&mut s, name);
        assert_eq!((remote_name(&s, BEN), remote_name(&s, CARL)), ("Ben".to_string(), name.to_string()));
        s.name = name.to_string();
        assert_eq!(remote_name(&s, CARL), direct::with_id(name, CARL), "this side has the name too");
    }
    // the accent as a letter of its own here and in one letter there
    let mut s = in_a_call_with_ben();
    s.name = "Zoe\u{308}".to_string();
    carl_comes_in_as(&mut s, "Zo\u{eb}");
    assert_eq!(remote_name(&s, CARL), direct::with_id("Zo\u{eb}", CARL));
}

/// The question about a relay that the window shows, with the headline.
fn relay_question_of(s: &MeetState) -> (String, String, UnknownRelay) {
    let view = incoming_view(s).expect("a question");
    let headline = view.headline();
    match view.question {
        Question::Relay { id, relay } => (headline, id, relay),
        other @ (Question::Call(_) | Question::Newcomer { .. }) => panic!("{other:?}"),
    }
}

/// Carl gives out an address with a relay of his own, and Ada calls it with "Without IP addresses" chosen.
#[test]
fn a_call_through_an_unknown_relay_waits_for_connect_once() {
    let _words = crate::l10n::in_english();
    let (carls, carls_url) = relay();
    let host = carls_url.replace("http://", "");
    let mut s = without_ip_addresses(SILENT_RELAY);
    s.direct.call_text = address(CARL, &[carls_url.as_str()]);
    assert_eq!(dial(&mut s), Update::RefreshDom);
    assert!(s.direct.outgoing.is_none(), "nothing rings");
    let (headline, id, asked) = relay_question_of(&s);
    assert_eq!(headline, format!("This address uses the relay {host}. Its operator will see your IP address."));
    // a click on a question about somebody else dials nobody
    connect_once(&mut s, DORA, &asked);
    assert!(s.direct.outgoing.is_none() && incoming_view(&s).is_some());
    // Cancel
    stay_away(&mut s, &id, &asked);
    assert!(incoming_view(&s).is_none() && s.direct.outgoing.is_none());
    assert_eq!(t_text(&s.direct.note), t("azmeet-direct-cancelled"));
    connect_once(&mut s, &id, &asked);
    assert!(s.direct.outgoing.is_none(), "the answer was given");
    // whom Ada called before has a name
    let call = Recent { name: "Carl".into(), mark: Mark::Nothing, address: s.direct.call_text.clone(), at: 1, outgoing: true };
    s.direct.recents = vec![call];
    dial(&mut s);
    assert_eq!(relay_question_of(&s).0, format!("Carl uses the relay {host}. Its operator will see your IP address."));
    // in a meeting the question does not stand, and does not come back after it
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::InRoom;
    }
    assert!(incoming_view(&s).is_none());
    connect_once(&mut s, &id, &asked);
    assert!(s.direct.outgoing.is_none());
    tick(&mut s);
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::Start;
    }
    assert!(incoming_view(&s).is_none());
    // Connect once
    assert!(!was_reached(&carls), "his relay saw the IP address of this computer");
    dial(&mut s);
    connect_once(&mut s, &id, &asked);
    assert!(s.direct.outgoing.as_ref().is_some_and(|out| out.who.is(CARL)) && incoming_view(&s).is_none());
    until_reached(&carls);
}

/// Ben brings Carl into the call, with Carl's id and a relay of Ben's own: a yes to Carl is none to Ben's relay.
#[test]
fn whom_ben_brings_in_with_a_relay_of_his_own_is_not_dialed_before_connect_once() {
    let _words = crate::l10n::in_english();
    let (bens, bens_url) = relay();
    let brought = || RosterPeer { ticket: address(CARL, &[bens_url.as_str()]), ..carl() };
    let asked_about_carl = || {
        let mut s = in_a_call_with_ben();
        let mut net = without_ip_addresses(SILENT_RELAY);
        (s.endpoint, s.room, s.direct.form) = (net.endpoint.take(), net.room.take(), AddressForm::WithoutAddresses);
        assert!(on_message(&mut s, 2, DirectMsg::Roster { peers: vec![brought()] }));
        assert_eq!(incoming_view(&s).map(|view| view.comes), Some(ui::Comes::BroughtBy("Ben".into())));
        admit(&mut s, CARL, "Carl");
        let (headline, id, asked) = relay_question_of(&s);
        assert_eq!(headline, format!("Carl uses the relay {}. Its operator will see your IP address.", bens_url.replace("http://", "")));
        assert_eq!(id, CARL);
        (s, asked)
    };
    // Cancel: he stays out, and Ben cannot bring him in again
    let (mut s, asked) = asked_about_carl();
    stay_away(&mut s, CARL, &asked);
    assert!(incoming_view(&s).is_none() && !on_message(&mut s, 2, DirectMsg::Roster { peers: vec![brought()] }));
    // he connects himself: there is nothing to dial, and a late click on Cancel does not turn him down
    let (mut s, asked) = asked_about_carl();
    on_connected(&mut s, 5, CARL);
    assert!(incoming_view(&s).is_none());
    connect_once(&mut s, CARL, &asked);
    stay_away(&mut s, CARL, &asked);
    on_message(&mut s, 5, joins("Carl"));
    assert!(s.direct.in_call_with(5));
    // Connect once
    let (mut s, asked) = asked_about_carl();
    assert!(!was_reached(&bens), "his relay saw the IP address of this computer");
    connect_once(&mut s, CARL, &asked);
    assert!(incoming_view(&s).is_none());
    until_reached(&bens);
}

/// Ben brings Carl in with Carl's id and a relay of Ben's own. What Carl says himself counts: whoever comes into the call later is sent to
/// his relay, and Ben's learns nobody's IP address by it.
#[test]
fn the_address_that_somebody_says_counts_and_not_the_one_ben_gives_them() {
    let bens = address(CARL, &["https://bens-relay.example.com"]);
    let carls = address(CARL, &["https://relay.example.com"]);
    let doras = address(DORA, &["https://relay.example.com"]);
    let brought = |way: Way| {
        let peer = RosterPeer { ticket: bens.clone(), ..carl() };
        match way {
            Way::TheyDial => DirectMsg::Expect { peer },
            Way::WeDial => DirectMsg::Roster { peers: vec![peer] },
        }
    };
    let passed_on = |s: &MeetState| s.direct.people.last().map(|(_, person)| RosterPeer::from(person).ticket);
    for way in [Way::TheyDial, Way::WeDial] {
        // (an address of somebody else is not his)
        for (says, counts) in [(&carls, &carls), (&doras, &bens)] {
            let mut s = in_a_call_with_ben();
            on_message(&mut s, 2, brought(way));
            on_connected(&mut s, 5, CARL);
            on_message(&mut s, 5, DirectMsg::Joins { name: "Carl".into(), ticket: says.clone() });
            let_in(&mut s, CARL);
            assert_eq!(passed_on(&s).as_ref(), Some(counts), "{way:?}");
        }
    }
    // his connection was faster than Ben's word about him
    let mut s = in_a_call_with_ben();
    on_connected(&mut s, 5, CARL);
    on_message(&mut s, 5, DirectMsg::Joins { name: "Carl".into(), ticket: carls.clone() });
    on_message(&mut s, 2, brought(Way::TheyDial));
    let_in(&mut s, CARL);
    assert_eq!(passed_on(&s), Some(carls));
}

/// What this AzMeet does not understand is a word it was sent for a reason: it does not go on as if nothing was said.
#[test]
fn whoever_is_not_understood_is_in_no_call() {
    let _words = crate::l10n::in_english();
    let says_so = |s: &MeetState| t_text(&s.notice).contains("different version");
    // Carl, whom Ada is asked about
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
    on_connected(&mut s, 5, CARL);
    assert!(on_not_understood(&mut s, 5) && says_so(&s));
    assert!(incoming_view(&s).is_none() && s.pending.is_empty() && s.direct.in_call_with(2));
    // Ben, who is in the call with Ada and Carl
    let mut s = in_a_call_with_ben();
    carl_comes_in_as(&mut s, "Carl");
    assert!(on_not_understood(&mut s, 2) && says_so(&s));
    assert!(!s.direct.in_call_with(2) && s.direct.in_call_with(5));
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [5]);
    // a connection that has nothing to do with a direct call
    assert!(!on_not_understood(&mut s, 9));
}

#[test]
fn whom_ada_turned_down_stays_out_and_is_not_asked_about_again() {
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
    on_connected(&mut s, 5, CARL);
    turn_down(&mut s, CARL);
    assert!(s.pending.is_empty() && incoming_view(&s).is_none());
    assert!(!on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }));
    assert_eq!(on_connected(&mut s, 6, CARL), Some(false));
    assert!(incoming_view(&s).is_none() && !s.direct.in_call_with(6) && s.pending.is_empty());
}

/// Ben says that Carl wants to come in, and gives Dora's address: a yes to Carl would call Dora.
#[test]
fn whom_ben_gives_the_address_of_somebody_else_is_not_asked_about() {
    for (id, ticket) in [(CARL, DORA), (CARL, ""), (CARL, "endpointcarl"), ("192.168.1.1", CARL), ("", CARL)] {
        let peer = || RosterPeer { id: id.into(), name: "Carl".into(), ticket: ticket.into() };
        let mut s = in_a_call_with_ben();
        assert!(!on_message(&mut s, 2, DirectMsg::Expect { peer: peer() }), "{id} at {ticket}");
        assert!(!on_message(&mut s, 2, DirectMsg::Roster { peers: vec![peer()] }), "{id} at {ticket}");
        assert!(s.direct.newcomers.is_empty() && incoming_view(&s).is_none());
    }
    // Beside somebody whose address fits.
    let mut s = in_a_call_with_ben();
    let false_one = RosterPeer { id: DORA.into(), name: "Dora".into(), ticket: BEN.into() };
    assert!(on_message(&mut s, 2, DirectMsg::Roster { peers: vec![false_one, carl()] }));
    assert_eq!(s.direct.newcomers.iter().map(|n| n.who.id()).collect::<Vec<_>>(), [CARL]);
}

#[test]
fn an_id_written_in_another_way_is_the_same_person() {
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
    turn_down(&mut s, CARL);
    for id in [CARL.to_uppercase(), format!("{CARL} ")] {
        assert!(!on_message(&mut s, 2, DirectMsg::Expect { peer: RosterPeer { id, ..carl() } }), "Ada said no to Carl already");
    }
    assert!(incoming_view(&s).is_none());
}

#[test]
fn a_yes_before_the_connection_counts_when_it_comes() {
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
    let_in(&mut s, CARL);
    assert!(incoming_view(&s).is_none() && !s.direct.in_call_with(5));
    assert_eq!(on_connected(&mut s, 5, CARL), Some(true));
    on_message(&mut s, 5, joins("Carl"));
    assert!(s.direct.in_call_with(5));
}

#[test]
fn a_connection_that_was_faster_than_the_word_about_it_waits_too() {
    let mut s = in_a_call_with_ben();
    assert_eq!(on_connected(&mut s, 5, CARL), Some(false));
    assert!(!on_message(&mut s, 5, joins("Carl the first")), "nobody spoke of him: nothing to show yet");
    assert!(on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }));
    assert!(s.direct.knocks.is_empty(), "it is dropped after ten seconds no more");
    assert_eq!(incoming_view(&s).map(|view| view.name).as_deref(), Some("Carl the first"));
    let_in(&mut s, CARL);
    assert!(s.direct.in_call_with(5));
}

/// Carl's window shows a room that Ada is in too, so his connection could be there for the chat of it.
#[test]
fn a_newcomer_from_a_room_of_adas_gets_into_the_call_when_his_connection_is_faster() {
    let connected = || {
        let mut s = in_a_call_with_ben();
        s.chat_known.insert(CARL.to_string(), "room-a".to_string());
        assert!(!peer_connected(&mut s, 5, CARL.to_string()));
        assert_eq!(s.chat_conns.len(), 1, "the chat, as far as anybody knows");
        s
    };
    let mut s = connected();
    on_message(&mut s, 5, joins("Carl"));
    assert!(on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }), "the dialog asks");
    assert!(s.chat_conns.is_empty(), "it is a call");
    let_in(&mut s, CARL);
    assert!(s.direct.in_call_with(5));
    // he only reads along in the room: nobody asks, and the connection stays
    let mut s = connected();
    s.clock = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or(s.clock);
    s.direct.knocks.iter_mut().for_each(|knock| knock.since_ms = 0);
    tick(&mut s);
    assert!(s.direct.knocks.is_empty() && s.chat_conns.len() == 1 && incoming_view(&s).is_none());
}

#[test]
fn a_roster_of_a_thousand_asks_about_eight_and_only_from_somebody_in_the_call() {
    // (about half of all numbers are the id of an endpoint)
    let reader = no_network();
    let ids: Vec<String> = (0..).map(|i: usize| format!("{i:064x}")).filter(|id| Reachable::in_address(&reader, id).is_some()).take(1000).collect();
    let peers = |n: usize| -> Vec<RosterPeer> {
        ids[..n].iter().map(|id| RosterPeer { id: id.clone(), name: "x".into(), ticket: id.clone() }).collect()
    };
    let mut s = in_a_call_with_ben();
    assert!(!on_message(&mut s, 9, DirectMsg::Roster { peers: peers(3) }), "a connection that is not in the call");
    assert!(s.direct.newcomers.is_empty());
    assert!(on_message(&mut s, 2, DirectMsg::Roster { peers: peers(1000) }));
    assert_eq!(s.direct.newcomers.len(), direct::MOST_NEWCOMERS);
    assert!(s.direct.newcomers.iter().all(|n| n.answer == Answer::Open), "nobody is dialed before a yes");
}

#[test]
fn a_newcomer_who_hangs_up_takes_the_question_along() {
    let mut s = in_a_call_with_ben();
    on_message(&mut s, 2, DirectMsg::Expect { peer: carl() });
    on_connected(&mut s, 5, CARL);
    assert!(on_disconnected(&mut s, 5));
    assert!(incoming_view(&s).is_none() && s.direct.in_call_with(2));
}

/// Ada calls Ben and accepted Ben's own call meanwhile, on connection 2.
fn who_called_each_other(rings_on: Option<u64>) -> MeetState {
    let mut s = ada();
    s.direct.in_call = true;
    s.direct.people.push((2, Person { who: at(BEN), name: "Ben".into() }));
    s.remotes.push(Remote::new(2, BEN.to_string()));
    s.direct.outgoing = Some(Outgoing {
        who: at(BEN),
        handle: rings_on,
        words: String::new(),
        since_ms: 0,
        accepted_meanwhile: vec![BEN.to_string()],
    });
    s
}

#[test]
fn two_who_call_each_other_and_both_accept_keep_the_same_connection() {
    let _words = crate::l10n::in_english();
    for (one, other) in [("a0", "b1"), ("A0", "b1"), ("b1", "a0")] {
        assert_ne!(direct::Stays::of(one, other), direct::Stays::of(other, one), "what is mine here is theirs over there");
    }
    // (without an endpoint the own id is empty, which is the smaller one)
    let mut s = who_called_each_other(Some(1));
    assert!(on_message(&mut s, 1, DirectMsg::Accept { name: "Ben".into(), ticket: String::new() }));
    assert!(s.direct.in_call && s.direct.outgoing.is_none());
    assert_eq!(s.direct.people.iter().map(|(handle, _)| *handle).collect::<Vec<_>>(), [1]);
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [1]);
}

#[test]
fn a_call_to_somebody_who_called_too_and_is_in_the_call_ends_without_a_word() {
    let _words = crate::l10n::in_english();
    // it comes up only now
    let mut s = who_called_each_other(None);
    assert_eq!(on_connected(&mut s, 1, BEN), Some(true));
    assert!(s.direct.outgoing.is_none() && s.direct.in_call_with(2));
    // their prompt went away with it
    let mut s = who_called_each_other(Some(1));
    assert!(on_disconnected(&mut s, 1));
    assert!(s.direct.outgoing.is_none() && s.direct.note.is_empty() && s.direct.in_call_with(2));
}

/// Ben dialed while Ada's call was on its way to him: her connection came up first on both sides, rings here and asks here.
#[test]
fn two_calls_on_one_connection_are_one_call_whoever_accepts() {
    let _words = crate::l10n::in_english();
    let on_one_connection = || {
        let mut s = who_called_each_other(Some(1));
        (s.direct.people, s.remotes) = (Vec::new(), Vec::new());
        s.direct.knocks.push(knock(1, BEN));
        s.direct.outgoing.as_mut().expect("it rings").accepted_meanwhile.clear();
        assert!(on_message(&mut s, 1, DirectMsg::Hello { name: "Ben".into(), ticket: String::new() }));
        assert_eq!(s.direct.incoming.as_ref().map(|call| call.handle), Some(1), "it asks");
        s
    };
    let in_the_call_on_1 = |s: &MeetState| s.direct.in_call_with(1) && s.remotes.len() == 1 && s.direct.outgoing.is_none() && s.direct.incoming.is_none();
    // Ben accepts: his answer comes on the connection that asks here
    let mut s = on_one_connection();
    let accept = || DirectMsg::Accept { name: "Ben".into(), ticket: String::new() };
    assert!(on_message(&mut s, 1, accept()));
    assert!(in_the_call_on_1(&s));
    // Ada accepts, and Ben's own answer comes after it
    let mut s = on_one_connection();
    let call = s.direct.incoming.take().expect("the prompt");
    s.direct.accepted_here(call.handle, call.who.id());
    assert!(s.direct.outgoing.is_none(), "nothing rings that could end the call later");
    start_call(&mut s, 1, Person { who: call.who, name: call.name }, call.words);
    assert!(!on_message(&mut s, 1, accept()));
    assert!(in_the_call_on_1(&s));
}

/// Ada called Carl, and entered a meeting with Ben before Carl took the call. Its people would have gone on hearing her in the call.
#[test]
fn a_call_that_still_rings_ends_when_its_caller_is_in_a_meeting() {
    let _words = crate::l10n::in_english();
    let ringing_in_a_meeting = || {
        let mut s = ada();
        s.room = Some(RoomSession::new(String::new(), Relay::Default));
        s.direct.outgoing =
            Some(Outgoing { who: at(CARL), handle: Some(5), words: String::new(), since_ms: 0, accepted_meanwhile: Vec::new() });
        assert!(!tick(&mut s) && s.direct.outgoing.is_some(), "it rings");
        s.room.as_mut().expect("a room").stage = Stage::InRoom;
        s.remotes.push(Remote::new(2, BEN.to_string()));
        s
    };
    let mut s = ringing_in_a_meeting();
    assert!(on_message(&mut s, 5, DirectMsg::Accept { name: "Carl".into(), ticket: String::new() }));
    assert!(!s.direct.in_call && s.direct.outgoing.is_none());
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2], "the meeting goes on");
    let mut s = ringing_in_a_meeting();
    assert!(tick(&mut s));
    assert!(s.direct.outgoing.is_none(), "it does not ring for the rest of its time");
}
