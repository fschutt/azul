use azcloud_kit::bridge::{LastStart, NewPort, Server};

use super::*;

fn said(view: &BridgeView) -> Vec<String> {
    let _words = crate::l10n::in_english();
    how_it_is(view).iter().map(azul_appkit::l10n::t_text).collect()
}

fn started(end: StartEnd, password: PasswordNote) -> LastLook {
    LastLook::Was(LastStart { end, password, new_ports: Vec::new() })
}

/// Each end of a start has a sentence of its own, and none is taken for a bridge that runs.
#[test]
fn the_page_says_why_the_bridge_does_not_run() {
    let mut view = BridgeView { at_login: true, now: Now::Starting, ..BridgeView::default() };
    view.last = started(StartEnd::PortTaken { server: Server::Imap, port: 1143 }, PasswordNote::Exposed);
    let says = said(&view);
    assert!(says.len() == 2 && says[0].contains("not running") && says[1].contains("port 1143"), "{says:?}");
    view.last = started(StartEnd::Failed { why: String::from("the keyring is closed") }, PasswordNote::Known);
    assert!(said(&view)[1].contains("the keyring is closed"));
    view.last = LastLook::NotReadable(String::from("last-start.json"));
    assert!(said(&view)[1].contains("last-start.json"));
    // turned off by the person: no news
    (view.now, view.at_login) = (Now::Off, false);
    assert_eq!(said(&view).len(), 1);
}

/// The new password is said until the person has copied it, also while the bridge runs.
#[test]
fn the_page_says_that_the_password_is_new() {
    let mut view = BridgeView { now: Now::Serves, ..BridgeView::default() };
    view.last = started(StartEnd::Serves, PasswordNote::Renewed);
    let says = said(&view);
    assert!(says.len() == 2 && says[1].contains("new password"), "{says:?}");
    view.last = started(StartEnd::Serves, PasswordNote::Known);
    assert_eq!(said(&view).len(), 1);
}

/// The access lay in a file that every program of the person can read, and only a line of the log could have said so.
#[test]
fn the_page_says_that_other_programs_can_read_the_access() {
    let mut view = BridgeView { now: Now::Serves, at_rest: AtRest::ClosedSoon, ..BridgeView::default() };
    assert_eq!(said(&view).len(), 1);
    view.at_rest = AtRest::Readable;
    let says = said(&view);
    assert!(says.len() == 2 && says[1].contains("other programs can read"), "{says:?}");
}

/// A port that changed is said with both numbers: the other programs still go to the old one.
#[test]
fn the_page_names_a_port_that_changed() {
    let new_ports = vec![NewPort { server: Server::Imap, before: 1143, now: 1144 }];
    let last = LastLook::Was(LastStart { end: StartEnd::Serves, password: PasswordNote::Renewed, new_ports });
    let says = said(&BridgeView { now: Now::Serves, last, ..BridgeView::default() });
    assert!(says.len() == 3 && says[1].contains("1143") && says[1].contains("1144"), "{says:?}");
}

/// "Copy password" is pressed before the port is typed: its sentence stays on the page, and only the one about the password goes.
#[test]
fn the_new_port_is_still_said_after_copy_password() {
    let new_ports = vec![NewPort { server: Server::Imap, before: 1143, now: 1144 }];
    let mut last = LastLook::Was(LastStart { end: StartEnd::Serves, password: PasswordNote::Renewed, new_ports });
    now_known(&mut last);
    let says = said(&BridgeView { now: Now::Serves, last, ..BridgeView::default() });
    assert!(says.len() == 2 && says[1].contains("1144"), "{says:?}");
}

/// The bridge was told to end when the mail is out. "Cancel" tells it to go on; under a question it has heard nothing of, it only closes.
#[test]
fn cancel_while_the_bridge_sends_tells_it_to_go_on() {
    assert_eq!(after_cancel(&Question::StillSending), Some(Press::StayOn));
    assert_eq!(after_cancel(&Question::MailWaits(2)), None);
    assert_eq!(after_cancel(&Question::Removes), None);
}

/// "Off" with mail in the bridge is never said without the mail.
#[test]
fn a_bridge_that_is_off_says_what_it_has_not_sent() {
    let mut view = BridgeView { unsent: Unsent::Mails { count: 3, why: String::new() }, ..BridgeView::default() };
    let says = said(&view);
    assert!(says.iter().any(|line| line.contains("3 emails wait")), "{says:?}");
    view.now = Now::Serves;
    assert_eq!(said(&view).len(), 1, "one that runs sends them");
    view.unsent = Unsent::NotKnown(String::from("no access"));
    assert!(said(&view)[1].contains("no access"));
}

/// "Has left" is never said for "has no access any more": the page names the drive and the reason until the server has answered.
#[test]
fn an_access_that_has_not_ended_is_said_with_its_reason() {
    let _words = crate::l10n::in_english();
    let says = |leaving: Leaving| azul_appkit::l10n::t_text(&still_in_text("Photos", &leaving));
    let tried = says(Leaving::NotEnded(String::from("no network")));
    assert!(tried.contains("“Photos”") && tried.contains("has not ended yet"), "{tried}");
    assert!(tried.ends_with("Reason: no network"), "{tried}");
    assert!(!says(Leaving::NotAsked).contains("Reason"));
}

/// Mail that the bridge keeps is said also when it has no drive any more.
#[test]
fn mail_in_a_bridge_without_a_drive_is_said() {
    let _words = crate::l10n::in_english();
    let view = BridgeView { unsent: Unsent::Mails { count: 2, why: String::new() }, ..BridgeView::default() };
    assert!(mail_in_it(&view).is_some_and(|text| azul_appkit::l10n::t_text(&text).contains("2 emails wait here")));
    assert_eq!(mail_in_it(&BridgeView { now: Now::Serves, ..view }), None);
}

/// What the page of the bridge had as buttons is all there, the button is the next step, and only the removal is a danger.
#[test]
fn the_bridge_offers_what_it_had_and_the_button_is_the_next_step() {
    let _words = crate::l10n::in_english();
    let settings = BridgeSettings {
        state: PathBuf::new(),
        address: String::from("petra@example.com"),
        imap_port: 1143,
        smtp_port: 1025,
        dav_port: 1180,
        pim_port: 1181,
        keyring: String::from("file"),
        sends_as_azmail: false,
        drive: Some(String::from("d")),
    };
    let all = [
        ids::BRIDGE_CHANGE,
        ids::BRIDGE_COPY_ALL,
        ids::BRIDGE_COPY_PASSWORD,
        ids::BRIDGE_OFF,
        ids::BRIDGE_PASSWORD,
        ids::BRIDGE_REMOVE,
        ids::BRIDGE_START,
    ];
    let cases = [
        (Now::Starting, true, ids::BRIDGE_START, None),
        (Now::Serves, true, ids::BRIDGE_COPY_PASSWORD, Some(ids::BRIDGE_START)),
        (Now::Off, true, ids::BRIDGE_START, None),
        (Now::Off, false, ids::BRIDGE_START, Some(ids::BRIDGE_OFF)),
    ];
    for (now, at_login, main, missing) in cases {
        let list = bridge_commands(&BridgeView { now, at_login, ..BridgeView::default() }, &settings);
        for id in &all {
            assert_eq!(list.find(id.as_str()).is_none(), missing.as_ref().is_some_and(|gone| gone == id), "{}", id.as_str());
        }
        assert_eq!(list.main_command().map(|command| command.id.as_str()), Some(main.as_str()));
        let dangers: Vec<&str> = list.all().filter(|(weight, _)| *weight == commands::Weight::Danger).map(|(_, command)| command.id.as_str()).collect();
        assert_eq!(dangers, [ids::BRIDGE_REMOVE.as_str()]);
    }
}
