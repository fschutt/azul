//! A direct call on this side: the safety words of the prompt (CRYPTO-43d), a caller with another
//! version of AzMeet, and the people whom somebody in the call wants to bring in.

use super::*;
use crate::reachable::reachable_test::{at, no_network, BEN, CARL, DORA};

/// A window of Ada's. Nothing it says goes anywhere, and its own endpoint id is empty.
fn ada() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(no_network());
    s
}

/// A connection of Ben that said nothing yet.
fn knocked() -> MeetState {
    let mut s = ada();
    s.direct.knocks.push(Knock { handle: 7, id: BEN.to_string(), since_ms: 0 });
    s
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
        assert!(on_other_version(&mut s, 7));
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
    assert!(on_other_version(&mut s, 3));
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
        s.direct.knocks.push(Knock { handle: 7, id: ben_id.clone(), since_ms: 0 });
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

/// Without a relay the address is the bare id, and the note says that it is for the same network.
#[test]
fn the_screen_says_how_far_the_address_reaches() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.endpoint = Some(quiet_endpoint());
    s.direct.form = direct::AddressForm::WithoutAddresses;
    assert_eq!(view(&s).address, direct::OwnAddress { text: own_id(&s), reach: direct::Reach::SameNetwork });
    s.direct.form = direct::AddressForm::WithAddresses;
    // (which addresses the ticket holds may change from one moment to the next)
    let shown = view(&s).address;
    assert!(shown.reach == direct::Reach::Direct && shown.text != own_id(&s), "{shown:?}");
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
    RosterPeer { id: CARL.to_string(), name: "Carl\u{1b}[2J".into(), ticket: CARL.into() }
}

#[test]
fn whom_ben_brings_in_hears_nothing_before_ada_said_yes() {
    let mut s = in_a_call_with_ben();
    assert!(on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }), "the dialog asks");
    assert_eq!(on_connected(&mut s, 5, CARL), Some(false));
    assert!(!s.direct.in_call_with(5), "his connection alone opens no door");
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2], "nothing is sent to him, nothing of his is played");
    let view = incoming_view(&s).expect("the question");
    assert_eq!(view.comes, ui::Comes::BroughtBy("Ben".into()));
    assert!(!view.name.contains('\u{1b}'), "{:?}", view.name);
    assert_eq!(view.words.replace(code_blocks::NO_BREAK, " "), direct::safety_words("", CARL));
    // yes
    let_in(&mut s, CARL);
    assert!(s.direct.in_call_with(5) && s.pending.is_empty() && incoming_view(&s).is_none());
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2, 5]);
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
    assert_eq!(s.direct.newcomers.iter().map(|n| n.person.who.id()).collect::<Vec<_>>(), [CARL]);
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
    assert!(s.direct.in_call_with(5));
}

#[test]
fn a_connection_that_was_faster_than_the_word_about_it_waits_too() {
    let mut s = in_a_call_with_ben();
    assert_eq!(on_connected(&mut s, 5, CARL), Some(false));
    assert!(on_message(&mut s, 2, DirectMsg::Expect { peer: carl() }));
    assert!(s.direct.knocks.is_empty(), "it is dropped after ten seconds no more");
    let_in(&mut s, CARL);
    assert!(s.direct.in_call_with(5));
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
        s.direct.knocks.push(Knock { handle: 1, id: BEN.to_string(), since_ms: 0 });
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
