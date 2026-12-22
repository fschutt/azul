//! Where a mail without a sign-in goes, and what its recipients are told.

use super::*;
use crate::{
    send::TlsPolicy,
    testutil::{spawn_smtp_sink, SinkScript},
};

const NOBODY: &dyn Fn(&str) -> Result<Option<Vec<Mx>>, NoAnswer> = &|name| panic!("{name} is not looked up");

fn servers(domain: &str, found: Result<Option<Vec<Mx>>, NoAnswer>) -> Result<Vec<String>, RecipientStatus> {
    mail_servers(domain, "own.example", &|name| match name {
        "firma.example" => found.clone(),
        "own.example" => Ok(Some(Vec::new())),
        other => panic!("{other} is not looked up"),
    })
}

fn mx(hosts: &[&str]) -> Vec<Mx> {
    hosts.iter().map(|host| Mx { priority: 10, host: (*host).to_string() }).collect()
}

#[test]
fn the_mail_servers_of_a_domain_are_the_ones_it_names_else_itself() {
    let two = mx(&["a.firma.example", "b.firma.example"]);
    assert_eq!(servers("Firma.example.", Ok(Some(two))).unwrap(), ["a.firma.example", "b.firma.example"]);
    assert_eq!(servers("firma.example", Ok(Some(Vec::new()))).unwrap(), ["firma.example"]);
    // A name that is no host's is not connected to.
    assert_eq!(servers("firma.example", Ok(Some(mx(&["b\u{0}ad", "b.firma.example"])))).unwrap(), ["b.firma.example"]);
    let many = vec!["x.firma.example"; 40];
    assert_eq!(servers("firma.example", Ok(Some(mx(&many)))).unwrap().len(), MOST_SERVERS);
    // These need no question.
    for (domain, host) in [("localhost", "127.0.0.1"), ("mail.localhost", "127.0.0.1"), ("[192.0.2.7]", "192.0.2.7"), ("::1", "::1")] {
        assert_eq!(mail_servers(domain, "own.example", NOBODY).unwrap(), [host]);
    }
}

#[test]
fn no_such_domain_and_no_mail_there_are_final_and_a_silent_dns_is_not() {
    let code = |status| match status {
        Err(RecipientStatus::Rejected { reply, server }) => (reply.code, server),
        other => panic!("{other:?}"),
    };
    assert_eq!(code(servers("firma.example", Ok(None))), (550, String::new()));
    assert_eq!(code(servers("firma.example", Ok(Some(mx(&[""]))))), (556, String::new()));
    let Err(RecipientStatus::Deferred { reply: None, reason }) = servers("firma.example", Err(NoAnswer)) else { panic!() };
    assert!(reason.starts_with("the mail server of firma.example could not be found: the DNS of this device did not answer"), "{reason}");
    // A network whose DNS does not know the person's own domain either says nothing about this one.
    for own in [Ok(None), Err(NoAnswer)] {
        let here = mail_servers("firma.example", "own.example", &|name| if name == "own.example" { own.clone() } else { Ok(None) });
        assert!(matches!(here, Err(RecipientStatus::Deferred { reply: None, .. })), "{here:?}");
    }
}

fn plain(port: u16) -> SendSettings {
    SendSettings { tls: TlsPolicy::Off, direct_port: port, ..SendSettings::default() }
}

fn to(addresses: &[&str]) -> Vec<String> {
    addresses.iter().map(|a| (*a).to_string()).collect()
}

const MAIL: &[u8] = b"Subject: x\r\n\r\nhi\r\n.dot\r\n";

#[test]
fn a_mail_goes_to_the_next_server_when_the_first_is_not_there() {
    let (port, seen) = spawn_smtp_sink(SinkScript { rcpt: vec![(String::from("cy@firma.example"), String::from("550 5.1.1 no such user"))], ..SinkScript::default() });
    // The first has no address: `.invalid` never has one.
    let hosts = to(&["gone.invalid", "127.0.0.1"]);
    let outcomes = to_one_of(&plain(port), &hosts, port, "ada@example.org", &to(&["ben@firma.example", "cy@firma.example"]), MAIL, PATIENCE);
    assert_eq!(outcomes[0].status, RecipientStatus::Accepted { server: String::from("127.0.0.1") });
    assert!(matches!(&outcomes[1].status, RecipientStatus::Rejected { reply, server } if reply.code == 550 && server == "127.0.0.1"), "{outcomes:?}");
    let session = seen.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(session.message, "Subject: x\r\n\r\nhi\r\n.dot\r\n");
}

/// A server on this computer that says `hello`, then to each line what `says` gives for it, until that is `None`. It counts
/// the visits, and gives the lines it heard.
fn server(hello: &'static str, says: fn(&str, usize) -> Option<&'static str>) -> (u16, mpsc::Receiver<Vec<String>>) {
    use std::io::{BufRead as _, BufReader, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        for (visit, stream) in listener.incoming().map_while(Result::ok).enumerate() {
            let mut out = stream.try_clone().unwrap();
            let _ = out.write_all(hello.as_bytes());
            let mut heard = Vec::new();
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                heard.push(line.clone());
                let Some(answer) = says(&line, visit) else { break };
                let _ = out.write_all(answer.as_bytes());
            }
            let _ = out.shutdown(std::net::Shutdown::Both);
            let _ = tell.send(heard);
        }
    });
    (port, told)
}

/// The usual answers.
fn usual(line: &str) -> &'static str {
    match line {
        "DATA" => "354 go\r\n",
        "." => "250 taken\r\n",
        "QUIT" => "221 bye\r\n",
        l if ["EHLO", "MAIL", "RCPT"].iter().any(|w| l.starts_with(w)) => "250 ok\r\n",
        _ => "",
    }
}

fn twice(port: u16, patience: Duration) -> RecipientStatus {
    let hosts = to(&["127.0.0.1", "127.0.0.1"]);
    to_one_of(&plain(port), &hosts, port, "ada@example.org", &to(&["ben@firma.example"]), MAIL, patience).remove(0).status
}

/// A server that takes the mail and hangs up without an answer may have it: the next one does not get it too.
#[test]
fn a_mail_that_may_have_arrived_is_given_to_no_second_server() {
    let (port, heard) = server("220 hello\r\n", |line, _| if line == "." { None } else { Some(usual(line)) });
    let status = twice(port, PATIENCE);
    assert!(matches!(status, RecipientStatus::Deferred { reply: None, .. }), "{status:?}");
    assert!(heard.recv_timeout(Duration::from_secs(30)).unwrap().iter().any(|line| line == "."));
    assert!(heard.recv_timeout(Duration::from_millis(300)).is_err(), "nobody came again");
}

#[test]
fn a_server_that_says_not_now_or_hangs_up_early_makes_room_for_the_next() {
    for early in [Some("452 full\r\n"), None] {
        let says: fn(&str, usize) -> Option<&'static str> = match early {
            Some(_) => |line, visit| Some(if visit == 0 && line.starts_with("MAIL") { "452 full\r\n" } else { usual(line) }),
            None => |line, visit| if visit == 0 && line.starts_with("MAIL") { None } else { Some(usual(line)) },
        };
        let (port, _heard) = server("220 hello\r\n", says);
        assert_eq!(twice(port, PATIENCE), RecipientStatus::Accepted { server: String::from("127.0.0.1") });
    }
    // Each of them wants nothing of us: that is an answer.
    let (port, _heard) = server("554 not you\r\n", |line, _| Some(usual(line)));
    let status = twice(port, PATIENCE);
    assert!(matches!(&status, RecipientStatus::Rejected { reply, .. } if reply.code == 554), "{status:?}");
}

/// Two answers to one command: from there on each answer is the one to the step before. The refusal behind the text must not
/// be read as "taken", nor the go-ahead.
#[test]
fn a_server_that_is_out_of_step_is_not_believed() {
    let (port, heard) = server("220 hello\r\n", |line, _| {
        Some(match line {
            l if l.starts_with("RCPT") => "250 ok\r\n250 ok\r\n",
            "." => "550 no\r\n",
            l => usual(l),
        })
    });
    let status = twice(port, PATIENCE);
    assert!(matches!(status, RecipientStatus::Deferred { reply: None, .. }), "{status:?}");
    assert!(!heard.recv_timeout(Duration::from_secs(30)).unwrap().iter().any(|line| line.starts_with("Subject")), "no text went out");
}

#[test]
fn a_server_that_keeps_us_waiting_has_an_end_and_gets_the_text_never() {
    // Silent behind the greeting.
    let (port, heard) = server("220 hello\r\n", |line, _| Some(if line.starts_with("RCPT") { "" } else { usual(line) }));
    let start = Instant::now();
    let status = twice(port, Duration::from_millis(400));
    assert!(matches!(&status, RecipientStatus::Deferred { reply: None, reason } if reason.contains("took too long")), "{status:?}");
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    assert!(heard.try_recv().is_err(), "it still waits for us");
}

#[test]
fn a_server_that_does_not_encrypt_gets_nothing_and_every_recipient_has_an_outcome() {
    let (port, seen) = spawn_smtp_sink(SinkScript::default());
    let settings = SendSettings { tls: TlsPolicy::Required, ..plain(port) };
    let recipients = to(&["ben@localhost", "J\u{fc}rgen <j\u{fc}rgen@localhost>"]);
    let outcomes = deliver(&settings, None, "ada@example.org", &recipients, MAIL, NOBODY);
    let of = |address: &str| &outcomes.iter().find(|o| o.address == address).unwrap().status;
    assert!(matches!(of("ben@localhost"), RecipientStatus::Deferred { reply: None, reason } if reason.contains("no STARTTLS")), "{outcomes:?}");
    assert!(matches!(of("j\u{fc}rgen@localhost"), RecipientStatus::Rejected { reply, .. } if reply.code == 553), "{outcomes:?}");
    let session = seen.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(!session.commands.iter().any(|c| c.starts_with("MAIL")), "{:?}", session.commands);
}
