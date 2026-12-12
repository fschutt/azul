use super::*;

use crate::mail_relay::RelayEntry;

fn limits() -> Limits {
    Limits::default()
}

fn report(lines: &[&str]) -> ProbeReport {
    let text: String = lines.iter().map(|l| format!("AZ-RELAY={l}\n")).collect();
    parse_probe(&text, &limits())
}

#[test]
fn the_script_has_the_secret_in_its_text_and_never_in_the_command_line() {
    let secret = Secret::new("s3cret-value");
    let script = probe_script("relay.example.org", 587, ProbeMode::Starttls, Some(("user", &secret))).unwrap();
    assert_eq!(script.lines().next().unwrap(), "timeout 30 bash <<'AZPROBE'", "the first line is the only command: its text is all that a process list shows");
    assert!(script.ends_with("AZPROBE\n"));
    assert!(script.contains("HOST='relay.example.org'") && script.contains("PORT=587") && script.contains("MODE=starttls"));
    assert!(script.contains("USER_NAME='user'") && script.contains("PASS_WORD='s3cret-value'"));
    let shown = probe_script_shown("relay.example.org", 587, ProbeMode::Starttls, Some(("user", &secret))).unwrap();
    assert!(!shown.contains("s3cret") && shown.contains("PASS_WORD='***'"));
    assert_eq!(shown.lines().count(), script.lines().count());
}

#[test]
fn a_look_without_a_login_has_no_user_and_no_secret() {
    let script = probe_script("relay.example.org", 465, ProbeMode::Implicit, None).unwrap();
    assert!(script.contains("USER_NAME=''") && script.contains("PASS_WORD=''") && script.contains("MODE=implicit"));
}

#[test]
fn a_secret_with_a_quote_is_quoted_for_the_shell() {
    let script = probe_script("relay.example.org", 587, ProbeMode::Starttls, Some(("u", &Secret::new("it's")))).unwrap();
    assert!(script.contains(r"PASS_WORD='it'\''s'"), "{script}");
}

#[test]
fn a_host_user_or_secret_that_could_break_the_script_is_refused() {
    let secret = Secret::new("s");
    for host in ["", "a b", "a'b", "a$b", "a`b", "a\nb", "a\"b", "a\\b"] {
        assert!(probe_script(host, 587, ProbeMode::Starttls, None).is_none(), "{host:?}");
    }
    assert!(probe_script("h.example.org", 587, ProbeMode::Starttls, Some(("a\nb", &secret))).is_none());
    assert!(probe_script("h.example.org", 587, ProbeMode::Starttls, Some(("", &secret))).is_none());
    assert!(probe_script("h.example.org", 587, ProbeMode::Starttls, Some(("u", &Secret::new("a\nAZPROBE\nb")))).is_none());
    assert!(probe_script("h.example.org", 587, ProbeMode::Starttls, Some(("u", &Secret::new("")))).is_none());
}

#[test]
fn the_mode_follows_the_entry() {
    let e = |port| RelayEntry::new("example.org", None, "relay.example.org", port, "u", &limits()).unwrap();
    assert_eq!(ProbeMode::of(&e(587)), ProbeMode::Starttls);
    assert_eq!(ProbeMode::of(&e(2525)), ProbeMode::Starttls);
    assert_eq!(ProbeMode::of(&e(465)), ProbeMode::Implicit);
    let script = probe_entry_script(&e(465), &Secret::new("k")).unwrap();
    assert!(script.contains("MODE=implicit") && script.contains("PORT=465"));
}

#[test]
fn a_good_look_reads_as_ready_and_every_part_is_in_the_report() {
    let r = report(&["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "code=235", "auth=ok"]);
    assert_eq!(
        r,
        ProbeReport { started: true, connected: Some(true), banner: Some(220), starttls: Some(true), tls_ok: Some(true), auth: Some(AuthResult::Ok), code: Some(235) }
    );
    assert_eq!(r.verdict(ProbeMode::Starttls), RelayVerdict::Ready);
    assert_eq!(RelayVerdict::Ready.level(), Level::Ok);
}

#[test]
fn a_port_that_does_not_connect_and_a_port_that_never_answers_are_both_a_blocked_port() {
    assert_eq!(report(&["started", "connect=failed"]).verdict(ProbeMode::Starttls), RelayVerdict::PortBlocked);
    // the time limit of the script ended the look: nothing but the first line was printed
    assert_eq!(report(&["started"]).verdict(ProbeMode::Starttls), RelayVerdict::PortBlocked);
    // the script did not run at all
    assert_eq!(report(&[]).verdict(ProbeMode::Starttls), RelayVerdict::Unclear);
    assert_eq!(RelayVerdict::PortBlocked.level(), Level::Fail);
}

#[test]
fn a_greeting_that_is_not_a_mail_server_or_asks_to_wait_has_its_own_verdict() {
    assert_eq!(report(&["started", "connect=ok", "banner=554"]).verdict(ProbeMode::Plain), RelayVerdict::NotSmtp);
    assert_eq!(report(&["started", "connect=ok", "banner=none"]).verdict(ProbeMode::Plain), RelayVerdict::NotSmtp);
    assert_eq!(report(&["started", "connect=ok", "banner=421"]).verdict(ProbeMode::Plain), RelayVerdict::TryLater);
    assert_eq!(RelayVerdict::TryLater.level(), Level::Warn);
}

#[test]
fn a_relay_that_does_not_offer_protection_is_not_used_in_the_clear() {
    let r = report(&["started", "connect=ok", "banner=220", "starttls=not-offered", "tls=ok", "auth=untested"]);
    assert_eq!(r.verdict(ProbeMode::Starttls), RelayVerdict::NoTls);
    // in plain mode the relay need not offer it
    assert_eq!(report(&["started", "connect=ok", "banner=220", "starttls=not-offered", "tls=na", "auth=untested"]).verdict(ProbeMode::Plain), RelayVerdict::Ready);
}

#[test]
fn a_failed_handshake_is_a_tls_failure_even_without_a_greeting() {
    assert_eq!(report(&["started", "connect=ok", "tls=failed"]).verdict(ProbeMode::Implicit), RelayVerdict::TlsFailed);
    assert_eq!(report(&["started", "connect=ok", "banner=220", "tls=failed"]).verdict(ProbeMode::Starttls), RelayVerdict::TlsFailed);
}

#[test]
fn the_login_answers_are_wrong_password_try_later_no_login_or_untested() {
    let base = ["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok"];
    let with = |line: &'static str| {
        let mut lines = base.to_vec();
        lines.push(line);
        report(&lines).verdict(ProbeMode::Starttls)
    };
    assert_eq!(with("auth=refused"), RelayVerdict::WrongPassword);
    assert_eq!(with("auth=deferred"), RelayVerdict::TryLater);
    assert_eq!(with("auth=not-offered"), RelayVerdict::NoLogin);
    assert_eq!(with("auth=untested"), RelayVerdict::Ready);
    assert_eq!(report(&base).verdict(ProbeMode::Starttls), RelayVerdict::Unclear, "the look ended before the login");
    assert_eq!(RelayVerdict::WrongPassword.level(), Level::Fail);
    assert_eq!(RelayVerdict::Unclear.level(), Level::Warn);
}

#[test]
fn lines_that_are_not_ours_and_values_that_are_unknown_are_left_out() {
    let text = "Last login: today\nAZ-RELAY=connect=ok\nAZ-RELAY=banner=abc\nAZ-RELAY=auth=maybe\nAZ-RELAY=surprise=1\nAZ-RELAY=banner=220\nAZ-RELAY\nnoise AZ-RELAY=connect=failed\n";
    let r = parse_probe(text, &limits());
    assert_eq!((r.connected, r.banner, r.auth), (Some(true), Some(220), None));
    let long = format!("AZ-RELAY=banner={}\n", "9".repeat(1000));
    assert_eq!(parse_probe(&long, &limits()).banner, None);
}

#[test]
fn the_words_name_the_host_and_the_port() {
    for verdict in [
        RelayVerdict::Ready,
        RelayVerdict::PortBlocked,
        RelayVerdict::NotSmtp,
        RelayVerdict::NoTls,
        RelayVerdict::TlsFailed,
        RelayVerdict::WrongPassword,
        RelayVerdict::TryLater,
        RelayVerdict::NoLogin,
        RelayVerdict::Unclear,
    ] {
        let words = verdict.words("smtp.example.org", 2525);
        assert!(words.key.starts_with("azworkspace-relay-probe-"), "{verdict:?}");
        assert_eq!((words.get("host"), words.get("port")), (Some("smtp.example.org"), Some("2525")));
    }
}

#[test]
fn a_reply_of_the_relay_is_explained_by_its_code_and_a_few_known_words() {
    let key = |code, text: &str| explain_reply(code, text).key;
    for code in [421, 450, 451, 452, 454, 499, 400] {
        assert_eq!(key(code, "try again later"), "azworkspace-relay-reply-delay", "{code}");
    }
    for code in [530, 534, 535, 538] {
        assert_eq!(key(code, "authentication failed"), "azworkspace-relay-reply-login", "{code}");
    }
    assert_eq!(key(554, "Message rejected: Email address is not verified."), "azworkspace-relay-reply-sender");
    assert_eq!(key(550, "Sender address rejected"), "azworkspace-relay-reply-sender");
    assert_eq!(key(550, "mailbox unavailable"), "azworkspace-relay-reply-refused");
    assert_eq!(key(553, ""), "azworkspace-relay-reply-refused");
    assert_eq!(key(250, "ok"), "azworkspace-relay-reply-unknown");
    assert_eq!(key(600, ""), "azworkspace-relay-reply-unknown");
    assert_eq!(explain_reply(451, "x").get("code"), Some("451"));
    // the text of the relay is never in the words
    assert!(explain_reply(554, "secret-looking text").args.iter().all(|(_, v)| !v.contains("secret-looking")));
}

// ---- the TLS path, as it was read from a real `openssl s_client` (OpenSSL 3.0.2, ubuntu-22.04) ----
// The runs against the relay simulator with TLS are in `azlin-workspace-testbeds` (`smtp_relay_tls_test`).

#[test]
fn the_look_over_starttls_reads_the_greeting_and_the_list_itself_before_it_asks_for_tls() {
    // `openssl s_client -starttls smtp` prints nothing of the greeting and the list of the plain half,
    // so a script that looks for them in its output reads TLS as failed for every relay
    let script = probe_script("relay.example.org", 587, ProbeMode::Starttls, None).unwrap();
    assert!(script.contains("if [ \"$MODE\" = starttls ]; then\n  # the plain half"), "{script}");
    assert!(script.contains("grep -Eiq '^250[- ]STARTTLS'"), "the list is read for the word STARTTLS at the start of a line");
    assert!(script.contains("starttls=not-offered; exit 0"), "a relay that does not list it gets no TLS and no login");
    assert!(!script.contains("*220*)"), "the greeting is not searched for in the output of s_client");
}

#[test]
fn the_look_checks_the_chain_and_the_name_of_the_certificate_and_stops_at_the_first_error() {
    let script = probe_script("relay.example.org", 465, ProbeMode::Implicit, None).unwrap();
    assert!(script.contains("-verify_return_error"), "a certificate that does not verify ends the handshake");
    assert!(script.contains("-servername \"$HOST\" -verify_hostname \"$HOST\""), "a name is checked against the certificate and sent as the server name");
    assert!(script.contains("-verify_ip \"$HOST\""), "an address is checked against the address names of the certificate");
    assert!(script.contains("grep -Eq '^(Verification: OK|Verify return code: 0 \\(ok\\))'"), "TLS is ok only when s_client says that the certificate verified");
    assert!(script.contains("'^New, (NONE)'"), "no cipher is no TLS");
}

#[test]
fn a_login_without_an_answer_is_a_delay_and_not_a_refusal() {
    // the answer of the relay to the login is the last 235, 4xx or 5xx line of the output; none is no answer
    let script = probe_script("relay.example.org", 587, ProbeMode::Starttls, Some(("u", &Secret::new("p")))).unwrap();
    assert!(script.contains("if [ -z \"$CODE\" ]; then out auth=deferred"), "{script}");
    assert_eq!(report(&["started", "connect=ok", "banner=220", "starttls=offered", "tls=ok", "auth=deferred"]).verdict(ProbeMode::Starttls), RelayVerdict::TryLater);
}
