//! What the first reading of the update found: mail that the new server takes must never be taken away, and one red line is not a fault.

use super::*;

/// What the mailboxes hold and what they should: every mail the new release said yes to is there.
fn nothing_lost(server: &Server) {
    let (mails, accepted) = server.read(|s| (s.mails, s.accepted));
    assert_eq!(mails, 42 + accepted, "{accepted} mails were accepted");
}

#[test]
fn a_mail_the_new_server_said_yes_to_is_never_taken_away_by_the_way_back() {
    // mail programs (465, 993) and other servers (25) are there the moment it runs
    let server = Server::healthy().with(|s| (s.people, s.new_sick) = (true, Sick::Certificate));
    let finish = with_mail(&server, |up, on| up.run(&to_spec(), on)).0.unwrap();
    assert!(matches!(finish, Finish::RolledBack { .. }), "{finish:?}");
    nothing_lost(&server);
    assert_eq!(server.read(|s| s.accepted), 0, "it could not say yes to one");
}

#[test]
fn a_test_of_somebody_else_takes_nothing_from_an_update() {
    let server = Server::healthy();
    let (target, reach, limits) = (target(), answers(), Limits::default());
    let check = MailCheck { ssh: &server, target: &target, reach: &reach, names: &GoodNames, domain: "example.org", mail_host: "mail.example.org", accounts: &[], mailboxes: 3, between: Duration::ZERO, limits: &limits };
    let finish = Upgrade::new(&server, &target, &reach, &limits)
        .with_mail(check)
        .run(&to_spec(), &mut |step, event| {
            // his mailboxes are made, and he presses "Test mail" on another computer
            if step == UpStep::MailBefore && matches!(event, Event::Done(_)) {
                assert!(check.run().is_ok());
            }
        })
        .unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }), "{finish:?}");
    assert!(server.read(|s| s.testers.is_empty()), "both took theirs away");
}

#[test]
fn a_red_line_that_is_gone_when_it_is_asked_again_takes_nothing_back() {
    let server = Server::healthy().with(|s| (s.new_sick, s.sick_looks) = (Sick::Arrival, 1));
    let finish = with_mail(&server, |up, on| up.run(&to_spec(), on)).0.unwrap();
    assert!(matches!(finish, Finish::Upgraded { .. }), "{finish:?}");
}

#[test]
fn a_network_that_is_away_here_takes_nothing_back() {
    /// Every port answers until the new version runs, and none after that.
    struct Away<'a>(&'a Server);
    impl Reach for Away<'_> {
        fn can_connect(&self, _host: &str, _port: u16) -> bool {
            self.0.read(|s| s.link == OLD)
        }
    }
    let server = Server::healthy();
    let (target, reach, limits) = (target(), Away(&server), Limits::default());
    let check = MailCheck { ssh: &server, target: &target, reach: &reach, names: &GoodNames, domain: "example.org", mail_host: "mail.example.org", accounts: &[], mailboxes: 3, between: Duration::ZERO, limits: &limits };
    let finish = Upgrade::new(&server, &target, &reach, &limits).with_mail(check).run(&to_spec(), &mut |_, _| {}).unwrap();
    assert!(!matches!(finish, Finish::RolledBack { .. }), "{finish:?}");
    assert_eq!((server.count("rollback"), server.read(|s| s.link.clone())), (0, NEW.to_string()));
}

#[test]
fn an_update_that_is_continued_and_whose_mail_is_broken_is_not_done() {
    let server = Server::healthy().with(|s| (s.lose_after, s.new_sick) = (Some("start"), Sick::Certificate));
    assert!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.is_err());
    let finish = with_mail(&server, |up, on| up.resume(&to_spec(), on)).0.unwrap();
    assert!(!matches!(finish, Finish::Upgraded { .. }), "{finish:?}");
}

#[test]
fn a_test_that_got_no_answer_is_not_shown_as_done() {
    let server = Server::healthy().with(|s| s.lose_after = Some("start"));
    assert!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.is_err());
    server.with_state(|s| s.always_fail = Some(("mail-ask", 1)));
    let (finish, events) = with_mail(&server, |up, on| up.resume(&to_spec(), on));
    assert!(!events.iter().any(|(step, event)| *step == UpStep::MailAfter && matches!(event, Event::Done(_))), "{events:?}");
    assert!(!matches!(finish, Ok(Finish::Upgraded { .. })), "{finish:?}");
}

#[test]
fn an_update_without_a_test_mailbox_that_works_is_not_begun() {
    for (change, why) in [(Some(("mail-begin", 1)), "it makes none"), (None, "they cannot sign in")] {
        let server = Server::healthy().with(|s| {
            s.always_fail = change;
            if change.is_none() {
                s.old_sick = Sick::Certificate;
            }
        });
        assert!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.is_err(), "{why}");
        assert_eq!((server.count("hold"), server.count("stop")), (0, 0), "{why}: nothing was changed");
    }
}

#[test]
fn an_update_whose_notes_could_not_be_read_again_is_not_begun() {
    let server = Server::healthy().with(|s| s.domains = 4000);
    assert!(run_upgrade(&server).0.is_err());
    assert_eq!((server.count("hold"), server.count("stop")), (0, 0));
}

#[test]
fn a_server_that_cannot_keep_others_out_is_not_updated_and_one_that_let_them_in_is_not_taken_back() {
    let server = Server::healthy().with(|s| s.cannot_hold = true);
    assert_eq!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.unwrap_err().key, "azworkspace-upgrade-cannot-hold");
    assert_eq!((server.count("mail-begin"), server.count("hold")), (0, 0));
    // the rule was fine a minute ago, and now others get in: their mail stays where it is
    let server = Server::healthy().with(|s| (s.leaks, s.people, s.new_sick) = (true, true, Sick::Certificate));
    let finish = with_mail(&server, |up, on| up.run(&to_spec(), on)).0.unwrap();
    let Finish::Undecided { found: InUse::Fault(why), .. } = &finish else { panic!("{finish:?}") };
    assert_eq!(why.key, "azworkspace-upgrade-not-closed");
    assert_eq!(server.count("rollback"), 0);
    nothing_lost(&server);
}

#[test]
fn a_fault_that_only_others_see_is_shown_and_the_person_decides() {
    struct Shut<'a>(&'a Server);
    impl Reach for Shut<'_> {
        fn can_connect(&self, _host: &str, port: u16) -> bool {
            port != 993 || self.0.read(|s| s.link == OLD)
        }
    }
    let server = Server::healthy().with(|s| s.people = true);
    let (target, reach, limits) = (target(), Shut(&server), Limits::default());
    let check = MailCheck { ssh: &server, target: &target, reach: &reach, names: &GoodNames, domain: "example.org", mail_host: "mail.example.org", accounts: &[], mailboxes: 3, between: Duration::ZERO, limits: &limits };
    let up = Upgrade::new(&server, &target, &reach, &limits).with_mail(check);
    let finish = up.run(&to_spec(), &mut |_, _| {}).unwrap();
    let Finish::Undecided { found: InUse::Fault(why), mail, .. } = &finish else { panic!("{finish:?}") };
    assert_eq!((why.key.as_str(), why.get("port")), ("azworkspace-mailcheck-port-bad", Some("993")));
    assert_eq!(mail.verdict, Verdict::Same, "the server itself is well");
    assert!(server.read(|s| s.testers.is_empty() && !s.held && s.accepted > 0));
    nothing_lost(&server);
    // the way back is there, and says what it costs
    let back = up.go_back(&to_spec(), &mut |_, _| {}).unwrap();
    assert!(matches!(back, Finish::RolledBack { since: Some(_), .. }), "{back:?}");
}

#[test]
fn a_connection_that_is_away_during_the_test_is_not_a_no() {
    let server = Server::healthy().with(|s| s.lose_after = Some("start"));
    assert!(with_mail(&server, |up, on| up.run(&to_spec(), on)).0.is_err());
    // away once: asked again. Away for good: the marker stays, and nothing goes back
    server.with_state(|s| s.lose_at = Some("mail-ask"));
    assert!(matches!(with_mail(&server, |up, on| up.resume(&to_spec(), on)).0.unwrap(), Finish::Upgraded { .. }));
    assert_eq!(server.count("rollback"), 0);
}
