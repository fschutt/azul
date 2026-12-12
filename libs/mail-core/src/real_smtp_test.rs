//! Signed-in submission against a real SMTP server: aiosmtpd, started by
//! `scripts/ci/mail_server_job.sh` (the variables it writes are `AZMAIL_REAL_*`). Every test is
//! ignored unless the cargo feature `real-server` is on: nothing listens on a developer's computer; the job runs
//! them with `--features real-server`.
//! The server keeps each mail it takes as `<n>.eml` with its envelope in `<n>.json`.

use std::path::PathBuf;

use micromail::RecipientStatus;

use crate::{
    account::{AuthKind, Secret},
    submit::{submit, SubmitFailure, SubmitSecurity, SubmitTarget},
};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("{name} is not set: these tests run through scripts/ci/mail_server_job.sh")
    })
}

fn target(port_var: &str, security: SubmitSecurity, password: &str, trust: bool) -> SubmitTarget {
    SubmitTarget {
        host: var("AZMAIL_REAL_HOST"),
        port: var(port_var).parse().expect("a port number"),
        security,
        username: var("AZMAIL_REAL_SMTP_USER"),
        auth: AuthKind::Password,
        secret: Secret::new(password.to_string()),
        helo: String::from("azmail.test"),
        extra_ca_file: trust.then(|| PathBuf::from(var("AZMAIL_REAL_CA"))),
        trusted_roots: None,
    }
}

const LETTER: &[u8] = b"Message-ID: <real-smtp@example.org>\r\nDate: Sat, 12 Sep 2026 10:00:00 +0200\r\n\
From: Ada Lovelace <ada@example.org>\r\nTo: ben@example.net\r\nSubject: Real SMTP\r\n\
MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nGr\xc3\xbc\xc3\x9fe aus T\xc3\xbcbingen.\r\n.\r\nA line that starts with a dot above.\r\n";

/// The mails the server kept, as (bytes, envelope).
fn kept() -> Vec<(Vec<u8>, serde_json::Value)> {
    let out = PathBuf::from(var("AZMAIL_REAL_SMTP_OUT"));
    let mut mails = Vec::new();
    let mut n = 1;
    while let Ok(bytes) = std::fs::read(out.join(format!("{n}.eml"))) {
        let envelope = std::fs::read_to_string(out.join(format!("{n}.json"))).unwrap_or_default();
        mails.push((bytes, serde_json::from_str(&envelope).unwrap_or_default()));
        n += 1;
    }
    mails
}

/// `starttls`: the server saw the connection upgrade (aiosmtpd names the session's TLS only after STARTTLS;
/// a connection that is TLS from the first byte is proved by the plain one being refused).
fn taken(port_var: &str, security: SubmitSecurity, starttls: bool) {
    let before = kept().len();
    let outcomes = submit(
        &target(port_var, security, &var("AZMAIL_REAL_PASSWORD"), true),
        "ada@example.org",
        &[String::from("ben@example.net")],
        LETTER,
    )
    .expect("the server takes the mail");
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].is_accepted(), "{outcomes:?}");
    let all = kept();
    assert_eq!(all.len(), before + 1, "the server kept one more mail");
    let (bytes, envelope) = &all[before];
    assert_eq!(envelope["from"], "ada@example.org");
    assert_eq!(envelope["to"][0], "ben@example.net");
    if starttls {
        assert_eq!(envelope["tls"], true, "the mail came over an encrypted connection");
    }
    assert_eq!(envelope["authenticated"], true);
    // The body arrives as sent: the umlauts, and the line that starts with a dot (dot-stuffed on
    // the wire, whole at the server).
    let text = String::from_utf8_lossy(bytes);
    assert!(text.contains("Grüße aus Tübingen."), "{text}");
    assert!(text.contains("\r\n.\r\nA line that starts with a dot above."), "{text}");
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_mail_goes_through_starttls_and_a_sign_in() {
    taken("AZMAIL_REAL_SMTP_STARTTLS_PORT", SubmitSecurity::StartTls, true);
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_mail_goes_through_tls_from_the_first_byte_and_a_sign_in() {
    taken("AZMAIL_REAL_SMTP_TLS_PORT", SubmitSecurity::ImplicitTls, false);
    // The port speaks TLS and nothing else: a connection in the clear gets nothing.
    let clear = submit(
        &target(
            "AZMAIL_REAL_SMTP_TLS_PORT",
            SubmitSecurity::Plain,
            &var("AZMAIL_REAL_PASSWORD"),
            true,
        ),
        "ada@example.org",
        &[String::from("ben@example.net")],
        LETTER,
    );
    assert!(clear.is_err(), "{clear:?}");
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_wrong_password_waits_for_the_user_and_hands_nothing_over() {
    let before = kept().len();
    for (port, security) in [
        ("AZMAIL_REAL_SMTP_STARTTLS_PORT", SubmitSecurity::StartTls),
        ("AZMAIL_REAL_SMTP_TLS_PORT", SubmitSecurity::ImplicitTls),
    ] {
        let refused = submit(
            &target(port, security, "not-the-password", true),
            "ada@example.org",
            &[String::from("ben@example.net")],
            LETTER,
        );
        assert!(matches!(refused, Err(SubmitFailure::Waits(_))), "{port}: {refused:?}");
    }
    assert_eq!(kept().len(), before, "nothing was handed over");
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_certificate_nobody_trusts_is_no_connection() {
    for (port, security) in [
        ("AZMAIL_REAL_SMTP_STARTTLS_PORT", SubmitSecurity::StartTls),
        ("AZMAIL_REAL_SMTP_TLS_PORT", SubmitSecurity::ImplicitTls),
    ] {
        let refused = submit(
            &target(port, security, &var("AZMAIL_REAL_PASSWORD"), false),
            "ada@example.org",
            &[String::from("ben@example.net")],
            LETTER,
        );
        assert!(refused.is_err(), "{port}: the password must not go to an untrusted server");
    }
}

#[test]
#[cfg_attr(
    not(feature = "real-server"),
    ignore = "needs the Dovecot and aiosmtpd of scripts/ci/mail_server_job.sh: cargo test --features real-server"
)]
fn a_refused_recipient_is_rejected_and_the_others_are_taken() {
    let outcomes = submit(
        &target(
            "AZMAIL_REAL_SMTP_STARTTLS_PORT",
            SubmitSecurity::StartTls,
            &var("AZMAIL_REAL_PASSWORD"),
            true,
        ),
        "ada@example.org",
        &[String::from("nobody@example.net"), String::from("ben@example.net")],
        LETTER,
    )
    .expect("the server answers");
    assert_eq!(outcomes.len(), 2);
    assert!(
        matches!(outcomes[0].status, RecipientStatus::Rejected { .. }),
        "{:?}",
        outcomes[0]
    );
    assert!(outcomes[1].is_accepted(), "{:?}", outcomes[1]);
}
