//! The state machine against the server of `server_test.rs`, first a good one and then bad ones. The time is a number, so a wait of minutes takes no time.

use ironrdp_pdu::nego::SecurityProtocol;
use ironrdp_rdpdr::pdu::efs::NtStatus;

use super::*;
use crate::server_test::{first_part, read_script, say, script, update, Act, Machine, Plan, Screen, Silent, Wish, HOST, PASSWORD, USER};

fn account(password: &str) -> Account {
    Account { user: USER.to_string(), domain: None, password: Zeroizing::new(password.to_string()) }
}

fn job() -> Job {
    Job::new("Get-Date", None, 60).unwrap()
}

fn job_with(new: &str) -> Job {
    Job::new("Get-Date", Some(Zeroizing::new(new.to_string())), 60).unwrap()
}

/// Carries the bytes between the two until the session is over, and moves the time on when both wait.
fn meet(session: &mut Session, machine: &mut Machine) -> (Vec<Event>, End, Duration) {
    let (mut events, mut now) = (Vec::new(), Duration::ZERO);
    for _ in 0..200_000 {
        let out = session.take();
        machine.feed(&out);
        let back = machine.take();
        if !back.is_empty() {
            session.feed(&back, now);
        }
        while let Some(event) = session.event() {
            events.push(event);
        }
        if let Some(end) = session.end() {
            let end = end.clone();
            machine.feed(&session.take());
            return (events, end, now);
        }
        if out.is_empty() && back.is_empty() {
            if machine.is_over {
                session.closed();
            } else {
                now = session.wake().max(now + Duration::from_millis(1));
                session.tick(now);
            }
        }
    }
    panic!("the session has no end");
}

fn start(plan: Plan, job: Job, limits: Limits) -> (Session, Machine) {
    let machine = Machine::new(plan);
    let session = Session::run(HOST, machine.certificate.hash(), &account(PASSWORD), job, limits);
    (session, machine)
}

fn go(plan: Plan) -> (Vec<Event>, End, Machine) {
    let (mut session, mut machine) = start(plan, job(), Limits::default());
    let (events, end, _) = meet(&mut session, &mut machine);
    (events, end, machine)
}

/// Where and why it stopped.
fn stop_of(end: End) -> (At, Why) {
    match end {
        End::Stopped(stop) => (stop.at, stop.why),
        End::Looked(_) | End::Ran(_) => panic!("it did not stop: {end:?}"),
    }
}

fn stops(plan: Plan) -> (At, Why) {
    stop_of(go(plan).1)
}

fn acts(lines: &[&str]) -> Plan {
    Plan { acts: script(lines), ..Plan::default() }
}

// ----- a good server

#[test]
fn a_look_fetches_the_certificate_and_no_more() {
    let mut machine = Machine::new(Plan::default());
    let mut session = Session::look(HOST, Limits::default());
    let (events, end, _) = meet(&mut session, &mut machine);
    let End::Looked(look) = end else { panic!("{end:?}") };
    assert_eq!(look, Look { certificate: machine.certificate.clone(), exchange: tls::Exchange::Hybrid });
    assert!(events.is_empty());
    assert_eq!(machine.sealed_bytes, 0, "no message of the sign-in");
}

#[test]
fn the_line_runs_and_its_text_and_its_code_come_back() {
    let (events, end, machine) = go(Plan::default());
    let expected = [Event::SignedIn(tls::Exchange::Hybrid), Event::Desktop, Event::Trying(Way::RunBox), Event::Started, Event::Running, Event::Said("hello".to_string())];
    assert_eq!((events.as_slice(), end), (&expected[..], End::Ran(0)));
    assert_eq!(machine.starts, 1);
}

#[test]
fn the_server_gets_the_script_with_the_line() {
    let (_, _, mut machine) = go(Plan::default());
    assert_eq!(machine.wire().done[1].data, *job().file(true));
    assert_eq!(machine.wire().names, [CLIENT]);
}

#[test]
fn another_exit_code_is_a_result_too() {
    let (_, end, _) = go(acts(&["AZ-RDP=started", "AZ-RDP=running", "AZ-RDP=end 101"]));
    // the server never closes, and the client ends on its own
    assert_eq!(end, End::Ran(101));
}

#[test]
fn the_older_way_to_sign_in_without_the_last_word_works() {
    let (_, end, _) = go(Plan { offers: SecurityProtocol::HYBRID, ..Plan::default() });
    assert_eq!(end, End::Ran(0));
}

#[test]
fn a_server_without_a_desktop_gets_the_line_in_its_console() {
    let (events, end, machine) = go(Plan { screen: Screen::Menu, ..Plan::default() });
    let tries: Vec<_> = events.iter().filter(|event| matches!(event, Event::Trying(_))).collect();
    assert_eq!(tries, [&Event::Trying(Way::RunBox), &Event::Trying(Way::RunBox), &Event::Trying(Way::Console)]);
    assert_eq!((end, machine.starts), (End::Ran(0), 1));
}

#[test]
fn the_question_for_the_rights_gets_a_yes() {
    let mut all = script(&["AZ-RDP=asking"]);
    all.push(Act::AwaitYes);
    all.extend(script(&["AZ-RDP=started", "AZ-RDP=running", "AZ-RDP=end 0"]));
    all.push(Act::SignOut);
    let (events, end, _) = go(Plan { acts: all, ..Plan::default() });
    assert_eq!(end, End::Ran(0));
    assert_eq!(&events[3..], [Event::Asking, Event::Started, Event::Running]);
}

#[test]
fn the_picture_may_start_anew() {
    let (_, end, _) = go(Plan { restarts: vec![(800, 600), (1024, 768)], ..Plan::default() });
    assert_eq!(end, End::Ran(0));
}

#[test]
fn a_new_password_goes_over_once() {
    let new = "a new one 42 ü";
    let mut all = script(&["AZ-RDP=started", "AZ-NEW=done"]);
    all.extend(script(&["AZ-RDP=running", "AZ-RDP=end 0"]));
    all.push(Act::SignOut);
    let (mut session, mut machine) = start(Plan { acts: all, ..Plan::default() }, job_with(new), Limits::default());
    let (events, end, _) = meet(&mut session, &mut machine);
    assert_eq!(end, End::Ran(0));
    assert!(events.contains(&Event::NewPassword(NewPassword::Done)));
    let reads: Vec<Vec<u8>> = machine.wire().done.iter().filter(|done| !done.data.is_empty()).map(|done| done.data.clone()).collect();
    assert_eq!(reads.len(), 2);
    assert_eq!(reads[0], *job_with(new).file(true));
    // once the server has it, no other program of that session can read it out of the folder
    assert_eq!(reads[1], *job_with(new).file(false));
}

#[test]
fn a_new_password_that_windows_does_not_take_is_said() {
    let (mut session, mut machine) = start(acts(&["AZ-RDP=started", "| PasswordPolicy", "AZ-NEW=refused", "AZ-RDP=running", "AZ-RDP=end 0"]), job_with("x"), Limits::default());
    let (events, end, _) = meet(&mut session, &mut machine);
    assert_eq!(end, End::Ran(0));
    assert!(events.contains(&Event::NewPassword(NewPassword::Refused)));
}

// ----- the sign-in

#[test]
fn the_user_and_the_password_are_not_in_the_open_bytes() {
    let (_, _, machine) = go(Plan::default());
    let wide = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    for secret in [USER.as_bytes().to_vec(), wide(USER), PASSWORD.as_bytes().to_vec(), wide(PASSWORD)] {
        assert!(!machine.open_bytes.windows(secret.len()).any(|part| part == secret));
    }
}

#[test]
fn a_wrong_password_is_refused() {
    let mut machine = Machine::new(Plan::default());
    let mut session = Session::run(HOST, machine.certificate.hash(), &account("wrong"), job(), Limits::default());
    let (events, end, _) = meet(&mut session, &mut machine);
    assert_eq!(stop_of(end), (At::SigningIn, Why::Refused(Refusal::Password)));
    assert!(events.is_empty());
}

#[test]
fn another_certificate_at_the_second_contact_gets_no_password() {
    let first = Machine::new(Plan::default());
    let mut second = Machine::new(Plan::default());
    let mut session = Session::run(HOST, first.certificate.hash(), &account(PASSWORD), job(), Limits::default());
    let (_, end, _) = meet(&mut session, &mut second);
    assert_eq!(stop_of(end), (At::Certificate, Why::OtherCertificate(second.certificate.clone())));
    assert_eq!(second.sealed_bytes, 0, "not one byte of the sign-in");
}

#[test]
fn somebody_who_passes_the_sign_in_on_is_found() {
    assert_eq!(stops(Plan { is_between: true, ..Plan::default() }), (At::SigningIn, Why::SomebodyBetween));
}

#[test]
fn a_server_that_does_not_ask_for_the_password_first_gets_none() {
    for offers in [SecurityProtocol::SSL, SecurityProtocol::empty()] {
        let (_, end, machine) = go(Plan { offers, ..Plan::default() });
        assert_eq!(stop_of(end), (At::Greeting, Why::NoNetworkSignIn), "{offers:?}");
        assert_eq!(machine.sealed_bytes, 0);
    }
}

#[test]
fn the_sign_in_from_before_2018_is_refused() {
    assert_eq!(stops(Plan { is_old: true, ..Plan::default() }), (At::SigningIn, Why::OldSignIn));
}

// ----- a server that does not answer

#[test]
fn a_silent_server_meets_the_time_limit() {
    let limits = Limits::default();
    for (silent, at) in [(Silent::AtOnce, At::Greeting), (Silent::InTls, At::Certificate), (Silent::InSignIn, At::SigningIn)] {
        let (mut session, mut machine) = start(Plan { silent, ..Plan::default() }, job(), Limits::default());
        let (_, end, now) = meet(&mut session, &mut machine);
        assert_eq!(stop_of(end), (at, Why::NoAnswer), "{silent:?}");
        assert_eq!(now, limits.sign_in);
    }
}

#[test]
fn a_server_that_does_not_take_the_folder() {
    let (mut session, mut machine) = start(Plan { silent: Silent::AtDesktop, ..Plan::default() }, job(), Limits::default());
    let (_, end, now) = meet(&mut session, &mut machine);
    let End::Stopped(stop) = end else { panic!("{end:?}") };
    assert_eq!((stop.at, stop.why, now), (At::Desktop, Why::NoFolder, Limits::default().desktop));
    let picture = stop.picture.unwrap();
    assert_eq!((picture.width, picture.height, picture.rgbx.len()), (1024, 768, 1024 * 768 * 4));
    // a policy that forbids it says so at once
    assert_eq!(stops(Plan { takes_folder: false, ..Plan::default() }), (At::Desktop, Why::NoFolder));
}

#[test]
fn a_script_that_never_starts_is_tried_five_times() {
    let (events, end, machine) = go(Plan { screen: Screen::Notice, ..Plan::default() });
    assert_eq!(stop_of(end), (At::Starting, Why::NotStarted));
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Trying(_))).count(), TRIES.len());
    assert_eq!(machine.starts, 0);
}

#[test]
fn a_script_that_goes_silent_meets_the_time_limit() {
    for (lines, at) in [(&[][..], At::Starting), (&["AZ-RDP=started"][..], At::Running), (&["AZ-RDP=started", "AZ-RDP=running"][..], At::Running), (&["AZ-RDP=asking"][..], At::Consent)] {
        assert_eq!(stops(acts(lines)), (at, Why::NoAnswer), "{lines:?}");
    }
}

#[test]
fn a_script_that_was_read_is_not_typed_again() {
    let (events, _, machine) = go(Plan { acts: read_script(), ..Plan::default() });
    assert_eq!(events.iter().filter(|event| matches!(event, Event::Trying(_))).count(), 1);
    assert_eq!(machine.starts, 1);
}

#[test]
fn a_connection_that_breaks_off_is_said() {
    let mut all = script(&["AZ-RDP=started", "AZ-RDP=running"]);
    all.push(Act::SignOut);
    assert_eq!(stops(Plan { acts: all, ..Plan::default() }), (At::Running, Why::Closed));
}

// ----- what the script says

#[test]
fn each_bad_end_of_the_script_is_its_own_case() {
    let ends = [("AZ-RDP=not-admin", Why::NotAdministrator), ("AZ-RDP=late", Why::Late), ("AZ-RDP=broken", Why::ScriptFailed), ("AZ-RDP=refused", Why::ConsentRefused)];
    for (line, why) in ends {
        let mut all = script(&["AZ-RDP=started", line]);
        all.push(Act::SignOut);
        assert_eq!(stops(Plan { acts: all, ..Plan::default() }), (At::Leaving, why), "{line}");
    }
}

#[test]
fn a_second_question_and_a_password_nobody_gave_are_faults() {
    let twice: Vec<Act> = script(&["AZ-RDP=asking"]).into_iter().chain([Act::AwaitYes]).chain(say(&["AZ-RDP=asking"])).collect();
    assert_eq!(stops(Plan { acts: twice, ..Plan::default() }).1, Why::ScriptFailed);
    assert_eq!(stops(acts(&["AZ-RDP=started", "AZ-NEW=done"])).1, Why::ScriptFailed);
}

#[test]
fn after_the_end_no_word_of_the_script_counts() {
    let (events, end, _) = go(acts(&["AZ-RDP=started", "AZ-RDP=running", "AZ-RDP=end 3", "| more", "AZ-RDP=end 0"]));
    assert_eq!(end, End::Ran(3));
    assert!(!events.contains(&Event::Said("more".to_string())));
}

// ----- a hostile server

#[test]
fn other_files_are_refused_over_the_whole_way() {
    let mut all = Vec::new();
    for path in ["\\..\\..\\.ssh\\id_ed25519", "\\secret.txt", "\\azci.ps1:x", "C:\\Windows\\win.ini"] {
        all.push(Act::Open(path, Wish::Read));
        all.push(Act::Open(path, Wish::Overwrite));
    }
    let count = all.len();
    all.extend(Plan::default().acts);
    let (_, end, mut machine) = go(Plan { acts: all, ..Plan::default() });
    assert!(machine.wire().done[..count].iter().all(|done| done.status == NtStatus::NO_SUCH_FILE && done.data.is_empty()));
    assert_eq!(end, End::Ran(0), "and the good requests after them are answered");
}

#[test]
fn endless_pictures_meet_the_limit_of_the_connection() {
    let mut plan = Plan::default();
    plan.acts.insert(0, Act::Flood(update(Fragmentation::Single, &[1, 0, 0, 0]).repeat(1000)));
    let (mut session, mut machine) = start(plan, job(), Limits { received: 1 << 20, ..Limits::default() });
    assert_eq!(stop_of(meet(&mut session, &mut machine).1).1, Why::TooMuch(TooMuch::Received));
}

#[test]
fn a_change_of_the_picture_in_endless_parts_meets_a_limit() {
    let mut plan = Plan::default();
    plan.acts.insert(0, Act::Flood(update(Fragmentation::Next, &[0; 8000]).repeat(16)));
    plan.acts.insert(0, Act::Raw(update(Fragmentation::First, &[0; 8000])));
    let (mut session, mut machine) = start(plan, job(), Limits { picture_parts: 1 << 20, ..Limits::default() });
    assert_eq!(stop_of(meet(&mut session, &mut machine).1).1, Why::TooMuch(TooMuch::Message));
}

#[test]
fn an_endless_message_to_the_folder_ends_the_connection() {
    // the folder is the second channel, and the channels are numbered from 1004 on
    let mut plan = Plan::default();
    plan.acts.insert(0, Act::Raw(first_part(1005, u32::MAX, &[0; 1600])));
    assert_eq!(stops(plan).1, Why::Damaged("session"));
}

#[test]
fn a_huge_picture_is_refused() {
    let huge = Why::TooMuch(TooMuch::Picture { width: 8000, height: 8000 });
    assert_eq!(stops(Plan { size: (8000, 8000), ..Plan::default() }).1, huge);
    assert_eq!(stops(Plan { restarts: vec![(8000, 8000)], ..Plan::default() }).1, huge);
}

#[test]
fn a_picture_that_starts_anew_for_ever_meets_a_limit() {
    assert_eq!(stops(Plan { restarts: vec![(800, 600); 40], ..Plan::default() }).1, Why::TooMuch(TooMuch::Restarts));
}

#[test]
fn an_answer_without_end_meets_a_limit() {
    let line = format!("| {}", "x".repeat(900));
    let lines: Vec<&str> = ["AZ-RDP=started", "AZ-RDP=running"].into_iter().chain(std::iter::repeat_n(line.as_str(), 50)).collect();
    let (mut session, mut machine) = start(acts(&lines), job(), Limits { answer: 10_000, ..Limits::default() });
    assert_eq!(stop_of(meet(&mut session, &mut machine).1), (At::Running, Why::TooMuch(TooMuch::Answer)));
}

#[test]
fn a_server_that_asks_and_does_not_take_the_answers_meets_a_limit() {
    let mut plan = Plan::default();
    plan.acts = vec![Act::Open("\\azci.ps1", Wish::Read), Act::ManyReads(200)];
    let (mut session, mut machine) = start(plan, job(), Limits { waiting: 100_000, ..Limits::default() });
    assert_eq!(stop_of(meet(&mut session, &mut machine).1).1, Why::TooMuch(TooMuch::Waiting));
}

#[test]
fn a_server_that_takes_no_characters_is_said() {
    assert_eq!(stops(Plan { takes_characters: false, ..Plan::default() }).1, Why::NoKeys);
}

#[test]
fn bytes_that_are_no_remote_desktop_end_the_connection() {
    let answers: [&[u8]; 6] = [b"HTTP/1.1 400 Bad Request\r\n\r\n", b"SSH-2.0-x\r\n", &[3, 0, 0, 0], &[3, 0, 0, 4], &[3, 0, 0xff, 0xff, 1, 2, 3], &[0xff; 100_000]];
    for answer in answers {
        let mut session = Session::look(HOST, Limits::default());
        session.feed(answer, Duration::ZERO);
        session.closed();
        let (at, why) = stop_of(session.end().unwrap().clone());
        assert_eq!(at, At::Greeting);
        assert!(matches!(why, Why::Damaged(_) | Why::Closed | Why::TooMuch(TooMuch::Message)), "{why:?}");
    }
}

/// A row of numbers that looks like chance and is the same in every run.
fn numbers(mut state: u64) -> impl FnMut() -> u8 {
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[3]
    }
}

/// Damaged messages after the sign-in: the session goes on or ends, and a panic of the library stays behind the wall.
#[test]
fn damaged_messages_do_no_harm() {
    let mut faults = 0;
    for seed in 1..=60 {
        let mut next = numbers(seed);
        let mut raw = Vec::new();
        for _ in 0..40 {
            let data: Vec<u8> = (0..usize::from(next())).map(|_| next()).collect();
            let mut message = update(Fragmentation::Single, &data);
            // another kind of update each time: a drawing, a picture, colours, a pointer
            if let Some(kind) = message.get_mut(if data.len() > 120 { 3 } else { 2 }) {
                *kind = next() & 0x0f;
            }
            raw.extend(message);
        }
        let result = azlin_contain::on_this_thread(move || {
            let mut plan = Plan::default();
            plan.acts.insert(0, Act::Raw(raw));
            go(plan).1
        });
        match result {
            Ok(End::Ran(0) | End::Stopped(_)) => {}
            Ok(end) => panic!("{end:?}"),
            Err(_) => faults += 1,
        }
    }
    println!("{faults} of 60 ended behind the wall");
}

#[test]
fn a_stop_by_the_person_ends_it_at_once() {
    let mut session = Session::look(HOST, Limits::default());
    session.cancel();
    assert_eq!(stop_of(session.end().unwrap().clone()), (At::Greeting, Why::Cancelled));
    assert_eq!(session.wake(), Limits::default().sign_in);
}

#[test]
fn a_host_that_is_no_name_is_said() {
    let mut machine = Machine::new(Plan::default());
    let mut session = Session::look("no name", Limits::default());
    assert_eq!(stop_of(meet(&mut session, &mut machine).1), (At::Greeting, Why::Host));
}

#[test]
fn the_debug_text_of_the_account_has_no_password() {
    let text = format!("{:?}", account(PASSWORD));
    assert!(text.contains(USER) && !text.contains("horse"), "{text}");
}
