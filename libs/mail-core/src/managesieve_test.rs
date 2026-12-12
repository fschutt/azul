//! ManageSieve against scripted servers.

use std::io::Cursor;

use super::*;

struct Scripted {
    said: Cursor<Vec<u8>>,
    wrote: Vec<u8>,
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.said.read(buf)
    }
}

impl Write for Scripted {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.wrote.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn client(said: &str) -> ManageSieve<Scripted> {
    ManageSieve::new(Scripted {
        said: Cursor::new(said.as_bytes().to_vec()),
        wrote: Vec::new(),
    })
}

fn wrote(client: ManageSieve<Scripted>) -> String {
    String::from_utf8_lossy(&client.stream.into_inner().wrote).into_owned()
}

const GREETING: &str = "\"IMPLEMENTATION\" \"Stalwart ManageSieve\"\r\n\"SIEVE\" \"fileinto vacation IMAP4FLAGS copy\"\r\n\"SASL\" \"PLAIN OAUTHBEARER\"\r\n\"STARTTLS\"\r\n\"MAXREDIRECTS\" \"1\"\r\n\"VERSION\" \"1.0\"\r\nOK \"ready\"\r\n";

#[test]
fn the_greeting_says_what_the_server_offers() {
    let caps = client(GREETING).greeting().unwrap();
    assert_eq!(caps.implementation, "Stalwart ManageSieve");
    assert!(caps.has_extension("FILEINTO") && caps.has_extension("imap4flags") && !caps.has_extension("body"));
    assert_eq!(caps.sasl, vec!["PLAIN", "OAUTHBEARER"]);
    assert!(caps.starttls);
    assert_eq!(caps.max_redirects, Some(1));
}

#[test]
fn plain_is_sent_with_its_first_response_and_a_wrong_password_is_a_no_with_its_text() {
    let mut ok = client("OK \"authenticated\"\r\n");
    ok.authenticate_plain("ada", "pw").unwrap();
    // "\0ada\0pw"
    assert_eq!(wrote(ok), "AUTHENTICATE \"PLAIN\" \"AGFkYQBwdw==\"\r\n");
    let mut no = client("NO (AUTHENTICATION-FAILED) \"Invalid credentials\"\r\n");
    assert_eq!(
        no.authenticate_plain("ada", "wrong"),
        Err(SieveError::No { code: String::from("AUTHENTICATION-FAILED"), text: String::from("Invalid credentials") })
    );
    let mut injected = client("");
    assert!(matches!(injected.authenticate_plain("ada\r\nDELETE", "x"), Err(SieveError::Protocol(_))));
    assert_eq!(wrote(injected), "");
}

#[test]
fn a_script_goes_as_a_literal_that_needs_no_wait_and_is_kept_under_its_name() {
    let mut pop = client("OK \"checked\"\r\nOK \"stored\"\r\nOK \"active\"\r\n");
    pop.check("keep;").unwrap();
    pop.put("azlin-rules", "require [\"fileinto\"];\r\nkeep;\r\n").unwrap();
    pop.set_active("azlin-rules").unwrap();
    assert_eq!(
        wrote(pop),
        "CHECKSCRIPT {5+}\r\nkeep;\r\nPUTSCRIPT \"azlin-rules\" {30+}\r\nrequire [\"fileinto\"];\r\nkeep;\r\n\r\nSETACTIVE \"azlin-rules\"\r\n"
    );
}

#[test]
fn a_script_the_server_refuses_says_why() {
    let mut pop = client("NO \"line 1: unknown command 'nonsense'\"\r\n");
    let refused = pop.put("x", "nonsense;").unwrap_err();
    assert!(matches!(refused, SieveError::No { ref text, .. } if text.contains("unknown command")), "{refused:?}");
    let mut quota = client("NO (QUOTA/MAXSIZE) \"too big\"\r\n");
    assert!(matches!(quota.put("x", "keep;"), Err(SieveError::No { ref code, .. }) if code == "QUOTA/MAXSIZE"));
}

#[test]
fn the_scripts_are_listed_with_the_active_one() {
    let mut pop = client("\"azlin-rules\" ACTIVE\r\n\"vacation\"\r\nOK \"done\"\r\n");
    assert_eq!(
        pop.list().unwrap(),
        vec![(String::from("azlin-rules"), true), (String::from("vacation"), false)]
    );
}

#[test]
fn a_script_comes_as_a_literal_and_is_read_whole() {
    let mut pop = client("{14}\r\nkeep;\r\nstop;\r\n\r\nOK\r\n");
    assert_eq!(pop.get("x").unwrap(), "keep;\r\nstop;\r\n");
    let mut huge = client("{99999999}\r\n");
    assert!(matches!(huge.get("x"), Err(SieveError::Protocol(_))));
}

#[test]
fn bye_and_the_end_of_the_stream_are_closed() {
    assert_eq!(client("BYE \"timeout\"\r\n").greeting(), Err(SieveError::Closed));
    assert_eq!(client("\"SIEVE\" \"fileinto\"\r\n").greeting(), Err(SieveError::Closed));
}

#[test]
fn starttls_and_the_stream_after_it() {
    let mut pop = client("OK \"Begin TLS negotiation now\"\r\n");
    pop.starttls().unwrap();
    assert!(pop.into_inner().is_ok());
    let mut early = client("OK \"Begin TLS negotiation now\"\r\n\"SIEVE\" \"fileinto\"\r\n");
    early.starttls().unwrap();
    assert!(early.into_inner().is_err(), "the server said more before the handshake");
}

#[test]
fn base64_matches_the_rfc_vectors() {
    for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
        assert_eq!(base64(plain.as_bytes()), coded);
    }
}

#[test]
fn a_line_with_a_literal_in_it_is_one_line() {
    let lines = {
        let mut pop = client("{4}\r\nab\"c ACTIVE\r\nOK\r\n");
        pop.list().unwrap()
    };
    assert_eq!(lines, vec![(String::from("ab\"c"), true)], "the literal replaces the first word");
}
