use std::{
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread,
};

use super::*;
use crate::{
    outside::settings::{MailSettings, Previews},
    server::Stands,
    visitor::{access::Mail, mail::Step},
};

/// How the mail server of a test behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::outside) enum Mood {
    Good,
    /// It knows no recipient at `refused.example.org`.
    NoSuchUser,
    /// It takes the text and refuses it at its end.
    Spam,
    /// It has the whole text and leaves without a word.
    GoneAfterText,
    /// It refuses the login.
    WrongLogin,
}

/// A mail server on the loopback. It keeps the text of each connection as it came.
pub(in crate::outside) struct Server {
    pub(in crate::outside) port: u16,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub(in crate::outside) fn new(mood: Mood) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let all = Arc::clone(&heard);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (stream, all) = (stream.unwrap(), Arc::clone(&all));
                thread::spawn(move || {
                    let text = talk(&stream, mood);
                    all.lock().unwrap().push(text);
                });
            }
        });
        Server { port, heard }
    }

    /// What the connections said that have ended, once there are `count` of them.
    pub(in crate::outside) fn heard(&self, count: usize) -> Vec<String> {
        for _ in 0..500 {
            let heard = self.heard.lock().unwrap().clone();
            if heard.len() >= count {
                return heard;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("the mail server had {} connections and not {count}", self.heard.lock().unwrap().len());
    }

    pub(in crate::outside) fn settings(&self) -> MailSettings {
        let server = Mail { host: "127.0.0.1".to_string(), port: self.port, implicit_tls: false, user: Some("owner-login".to_string()), password: Some(zeroize::Zeroizing::new("owner-password".to_string())), from: "blog@example.org".to_string() };
        MailSettings { server, per_hour: 10, previews: Previews::Hold }
    }
}

fn talk(stream: &TcpStream, mood: Mood) -> String {
    let mut out = stream;
    let mut reader = BufReader::new(stream);
    let mut heard = String::new();
    let mut say = |text: &str| out.write_all(format!("{text}\r\n").as_bytes());
    let _ = say("220 test");
    let mut in_text = false;
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
            return heard;
        }
        let line = String::from_utf8_lossy(&line).into_owned();
        heard.push_str(&line);
        let verb = line.trim_end().split(' ').next().unwrap_or("").to_string();
        let answer = match verb.as_str() {
            _ if in_text && line != ".\r\n" => continue,
            _ if in_text && mood == Mood::GoneAfterText => return heard,
            _ if in_text => {
                in_text = false;
                if mood == Mood::Spam { "554 5.7.1 looks like spam" } else { "250 2.0.0 Ok: queued as 4XYZ" }
            }
            "EHLO" => "250-test\r\n250-8BITMIME\r\n250 AUTH PLAIN LOGIN",
            "AUTH" if mood == Mood::WrongLogin => "535 5.7.8 not owner-login",
            "AUTH" => "235 ok",
            "RCPT" if mood == Mood::NoSuchUser && line.contains("@refused.example.org") => "550 5.1.1 anna@refused.example.org is unknown",
            "DATA" => {
                in_text = true;
                "354 go"
            }
            _ => "250 ok",
        };
        let _ = say(answer);
    }
}

/// A desk whose site has these settings, and what it wrote down.
fn desk(stand: Stand) -> (Desk, Arc<Mutex<Vec<Over>>>) {
    let over = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&over);
    let desk = Desk {
        site: "blog.example.org".to_string(),
        login: Arc::new(|user, password| (user == "v3" && password == "door").then_some(Caller { version: 3, started: Stands::OnSite })),
        stand: Arc::new(move || stand.clone()),
        whose: Arc::new(|_| Whose::Site),
        away: Arc::new(|_| None),
        open: Arc::new(|server| Handing::open(server, &|| Err("no TLS in this test".to_string()))),
        over: Arc::new(move |one| kept.lock().unwrap().push(one.clone())),
        counts: Arc::new(Counts::default()),
        now_ms: Arc::new(|| 1_800_000_000_000),
    };
    (desk, over)
}

/// An app at the door.
struct App {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    serving: Option<thread::JoinHandle<()>>,
}

impl App {
    fn new(desk: &Desk) -> App {
        let (stream, other) = UnixStream::pair().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let desk = desk.clone();
        let serving = Some(thread::spawn(move || serve(&other, &Guest::alone(), &desk)));
        let mut app = App { reader: BufReader::new(stream.try_clone().unwrap()), stream, serving };
        assert!(app.hear().starts_with("220 azproxy ESMTP azl-mail="));
        app
    }

    /// One that has signed in.
    fn ready(desk: &Desk) -> App {
        let mut app = App::new(desk);
        assert!(app.ask("EHLO app").contains("250 AUTH PLAIN LOGIN"));
        // \0v3\0door
        assert!(app.ask("AUTH PLAIN AHYzAGRvb3I=").starts_with("235 "));
        app
    }

    fn write(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).unwrap();
    }

    fn hear(&mut self) -> String {
        let mut all = String::new();
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line).unwrap() == 0 {
                return all;
            }
            all.push_str(&line);
            if line.as_bytes().get(3) != Some(&b'-') {
                return all;
            }
        }
    }

    fn ask(&mut self, line: &str) -> String {
        self.write(format!("{line}\r\n").as_bytes());
        self.hear()
    }

    /// A mail to one recipient; the answer to its end.
    fn mail(&mut self, to: &str, text: &str) -> String {
        assert!(self.ask("MAIL FROM:<app@made.up>").starts_with("250 "));
        assert!(self.ask(&format!("RCPT TO:<{to}>")).starts_with("250 "));
        assert!(self.ask("DATA").starts_with("354 "));
        self.write(text.as_bytes());
        self.ask(".")
    }

    fn leave(mut self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        self.serving.take().unwrap().join().unwrap();
    }
}

fn kinds(over: &Arc<Mutex<Vec<Over>>>) -> Vec<&'static str> {
    over.lock().unwrap().iter().map(|one| one.outcome.kind().word()).collect()
}

#[test]
fn a_mail_goes_out_with_the_sender_of_the_owner() {
    let server = Server::new(Mood::Good);
    let (desk, over) = desk(Stand::Set(Box::new(server.settings())));
    let mut app = App::ready(&desk);
    let text = "From: Anna Muster <anna@shop.example.org>\r\nTo: bob@example.net\r\nSubject: hello\r\nBcc: secret@example.net\r\nSender: x@y.example\r\n\r\nfirst\r\n..second\r\n";
    assert_eq!(app.mail("bob@Example.net", text), "250 2.0.0 Ok: queued as 4XYZ\r\n");
    assert!(app.ask("QUIT").starts_with("221 "));
    app.leave();
    let heard = server.heard(1).remove(0);
    assert!(heard.starts_with("EHLO example.org\r\nAUTH PLAIN "), "{heard}");
    assert!(heard.contains("\r\nMAIL FROM:<blog@example.org> BODY=8BITMIME\r\nRCPT TO:<bob@Example.net>\r\nDATA\r\n"), "{heard}");
    let mail = heard.split_once("DATA\r\n").unwrap().1;
    assert_eq!(mail, "To: bob@example.net\r\nSubject: hello\r\nFrom: \"Anna Muster\" <blog@example.org>\r\nReply-To: <anna@shop.example.org>\r\n\r\nfirst\r\n..second\r\n.\r\nQUIT\r\n");
    let over = over.lock().unwrap();
    assert_eq!(over.as_slice(), [Over { version: 3, domains: vec!["example.net".to_string()], recipients: 1, refused: 0, outcome: Outcome::Sent { answer: "250 2.0.0 Ok: queued as 4XYZ".to_string() } }]);
}

#[test]
fn a_site_without_a_mail_server_says_so_and_sends_nothing() {
    for (stand, word, answer, kind) in [
        (Stand::NotSetUp, NOT_SET_UP, "554 5.3.5 Mail is not set up for this site\r\n", "not-set-up"),
        (Stand::Unreadable { why: "damaged".to_string() }, UNREADABLE, "451 4.3.5 The mail settings of this site cannot be read\r\n", "unreadable"),
    ] {
        let (desk, over) = desk(stand);
        let (stream, other) = UnixStream::pair().unwrap();
        let asked = desk.clone();
        let serving = thread::spawn(move || serve(&other, &Guest::alone(), &asked));
        let mut first = String::new();
        BufReader::new(&stream).read_line(&mut first).unwrap();
        assert_eq!(first, format!("220 azproxy ESMTP {word}\r\n"));
        drop(stream);
        serving.join().unwrap();
        let mut app = App::ready(&desk);
        assert_eq!(app.ask("MAIL FROM:<app@made.up>"), answer);
        assert!(app.ask("RCPT TO:<bob@example.net>").starts_with("503 "));
        app.leave();
        assert_eq!(kinds(&over), [kind]);
    }
}

#[test]
fn nobody_sends_without_the_password_of_the_door() {
    let server = Server::new(Mood::Good);
    let (desk, over) = desk(Stand::Set(Box::new(server.settings())));
    let mut app = App::new(&desk);
    app.ask("EHLO app");
    assert!(app.ask("MAIL FROM:<app@made.up>").starts_with("530 "));
    assert!(app.ask("RCPT TO:<bob@example.net>").starts_with("503 ") && app.ask("DATA").starts_with("503 "));
    // \0v3\0wrong, no base64, a kind that is not offered; after three the door closes.
    assert!(app.ask("AUTH PLAIN AHYzAHdyb25n").starts_with("535 ") && app.ask("AUTH PLAIN %%%").starts_with("535 ") && app.ask("AUTH CRAM-MD5").starts_with("535 "));
    assert_eq!(app.hear(), "", "the door has closed");
    app.leave();
    // The way of the older programs, one line after the other.
    let mut app = App::new(&desk);
    assert_eq!((app.ask("AUTH LOGIN"), app.ask("djM="), app.ask("ZG9vcg==")), ("334 VXNlcm5hbWU6\r\n".to_string(), "334 UGFzc3dvcmQ6\r\n".to_string(), "235 2.7.0 Signed in\r\n".to_string()));
    app.leave();
    assert!(over.lock().unwrap().is_empty());
}

#[test]
fn what_the_mail_server_refuses_is_said_with_its_words() {
    let server = Server::new(Mood::NoSuchUser);
    let (desk, over) = desk(Stand::Set(Box::new(server.settings())));
    let mut app = App::ready(&desk);
    app.ask("MAIL FROM:<app@made.up>");
    assert_eq!(app.ask("RCPT TO:<anna@refused.example.org>"), "550 5.1.1 (hidden) is unknown (the mail server of this site)\r\n");
    assert!(app.ask("RCPT TO:<not an address>").starts_with("553 "));
    assert!(app.ask("RCPT TO:<a@b.example\rRCPT TO:<c@d.example>").starts_with("553 "), "one line is one command");
    assert!(app.ask("DATA").starts_with("554 "));
    app.leave();
    let server = Server::new(Mood::Spam);
    let (spam, more) = desk_of(&server);
    let mut app = App::ready(&spam);
    assert_eq!(app.mail("bob@example.net", "Subject: x\r\n\r\nbuy\r\n"), "554 5.7.1 looks like spam (the mail server of this site)\r\n");
    app.leave();
    assert_eq!((kinds(&over), kinds(&more)), (vec!["refused-here"], vec!["refused-by-server"]));
}

fn desk_of(server: &Server) -> (Desk, Arc<Mutex<Vec<Over>>>) {
    desk(Stand::Set(Box::new(server.settings())))
}

#[test]
fn a_server_that_leaves_with_the_mail_is_unknown_and_is_not_asked_again() {
    let server = Server::new(Mood::GoneAfterText);
    let (desk, over) = desk_of(&server);
    let mut app = App::ready(&desk);
    assert!(app.mail("bob@example.net", "Subject: x\r\n\r\nhello\r\n").starts_with("554 5.4.2 It is not known"));
    app.leave();
    assert_eq!(kinds(&over), ["unknown"]);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(server.heard(1).len(), 1, "one connection, and no second try");
}

#[test]
fn a_login_that_the_mail_server_refuses_is_for_the_owner() {
    let server = Server::new(Mood::WrongLogin);
    let (desk, over) = desk_of(&server);
    let mut app = App::ready(&desk);
    let answer = app.ask("MAIL FROM:<app@made.up>");
    assert!(answer.starts_with("451 ") && !answer.contains("owner-login"), "{answer}");
    app.leave();
    let detail = over.lock().unwrap()[0].outcome.detail();
    assert!(detail.contains("535 5.7.8 not (hidden)"), "{detail}");
}

#[test]
fn an_app_that_leaves_in_the_middle_sends_nothing() {
    let server = Server::new(Mood::Good);
    let (desk, over) = desk_of(&server);
    let mut app = App::ready(&desk);
    app.ask("MAIL FROM:<app@made.up>");
    app.ask("RCPT TO:<bob@example.net>");
    app.ask("DATA");
    app.write(b"Subject: x\r\n\r\nhalf of ");
    app.leave();
    let heard = server.heard(1).remove(0);
    assert!(!heard.contains("\r\n.\r\n"), "the mail server never heard the end: {heard}");
    assert_eq!(kinds(&over), ["given-up"]);
}

#[test]
fn the_limits_hold() {
    let server = Server::new(Mood::Good);
    let (desk, over) = desk_of(&server);
    let mut app = App::ready(&desk);
    assert!(app.ask("MAIL FROM:<a@b.example> SIZE=99999999999").starts_with("552 "));
    // Ten recipients in one hour: nine, then two more are one too many.
    app.ask("MAIL FROM:<a@b.example>");
    for number in 0..9 {
        assert!(app.ask(&format!("RCPT TO:<p{number}@example.net>")).starts_with("250 "));
    }
    app.ask("DATA");
    app.write(b"Subject: x\r\n\r\nhello\r\n");
    assert!(app.ask(".").starts_with("250 "));
    app.ask("MAIL FROM:<a@b.example>");
    app.ask("RCPT TO:<a@example.net>");
    app.ask("RCPT TO:<b@example.net>");
    assert!(app.ask("DATA").starts_with("451 4.7.1 "));
    // More recipients in one mail than a mail has.
    app.ask("MAIL FROM:<a@b.example>");
    let answers: Vec<bool> = (0..=MOST_RECIPIENTS).map(|number| app.ask(&format!("RCPT TO:<p{number}@example.net>")).starts_with("250 ")).collect();
    assert_eq!(answers.iter().filter(|good| **good).count(), MOST_RECIPIENTS);
    // The tenth goes, and then the hour is over: the mail server is not even asked.
    app.ask("RSET");
    assert!(app.mail("a@example.net", "Subject: x\r\n\r\nhello\r\n").starts_with("250 "));
    let calls = server.heard(3).len();
    assert!(app.ask("MAIL FROM:<a@b.example>").starts_with("451 4.7.1 "));
    app.leave();
    assert_eq!(kinds(&over), ["limit-size", "sent", "limit-hour", "limit-recipients", "sent", "limit-hour"]);
    assert_eq!(over.lock().unwrap()[3].refused, 1);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(server.heard(calls).len(), 4);
}

/// The deployment says that it is a preview; the app hears what it would hear on the site.
#[test]
fn a_preview_never_reaches_the_mail_server() {
    let server = Server::new(Mood::Good);
    let (mut desk, over) = desk_of(&server);
    desk.whose = Arc::new(|caller| if caller.version == 3 { Whose::Preview } else { Whose::Site });
    desk.open = Arc::new(|_: &Mail| -> Result<Handing, Fault> { panic!("no connection for a preview") });
    let mut app = App::ready(&desk);
    assert_eq!(app.mail("bob@example.net", "From: Shop <shop@b.example>\r\nX-Site: live\r\n\r\nyour order\r\n"), "250 2.0.0 Taken. This is a preview, so nobody gets the mail\r\n");
    // Its mails are as good as the ones of the site, or as bad. The hour of the site has ten recipients, and this is no mail of the site.
    app.ask("MAIL FROM:<a@b.example>");
    assert!(app.ask("RCPT TO:<not an address>").starts_with("553 "));
    app.ask("RSET");
    assert!(app.mail("bob@example.net", &format!("X: {}\r\n\r\nhello\r\n", "a".repeat(MOST_LINE + 10))).starts_with("554 5.6.0 "));
    assert!((0..12).all(|_| app.mail("anna@example.net", "Subject: x\r\n\r\nhello\r\n").starts_with("250 ")));
    app.leave();
    let over = over.lock().unwrap();
    assert_eq!(over[0], Over { version: 3, domains: vec!["example.net".to_string()], recipients: 1, refused: 0, outcome: Outcome::Held { to: "bob@example.net".to_string() } });
    assert_eq!(over.iter().filter(|one| one.outcome.kind().word() == "held").count(), 13);
    assert!(!desk.counts.is_full("mail", &Who::Site, hour_of(1), 1_800_000_000_000), "nothing of the hour of the site is used up");
}

/// Nobody knows whether a customer waits for it: it does not go out, and nobody is told that it did.
#[test]
fn a_mail_between_a_preview_and_the_site_is_refused_for_now() {
    let server = Server::new(Mood::Good);
    let (mut desk, over) = desk_of(&server);
    desk.whose = Arc::new(|_| Whose::NotKnown);
    desk.open = Arc::new(|_: &Mail| -> Result<Handing, Fault> { panic!("no connection for it") });
    let mut app = App::ready(&desk);
    assert!(app.ask("MAIL FROM:<a@b.example>").starts_with("451 4.3.2 "));
    app.leave();
    assert_eq!(kinds(&over), ["changing"]);
    // With the mails of the previews let out it is the same who sends it.
    let (mut desk, over) = self::desk(Stand::Set(Box::new(MailSettings { previews: Previews::Send, ..server.settings() })));
    desk.whose = Arc::new(|_| Whose::NotKnown);
    let mut app = App::ready(&desk);
    assert!(app.mail("bob@example.net", "Subject: x\r\n\r\nhello\r\n").starts_with("250 "));
    app.leave();
    assert_eq!(kinds(&over), ["sent"]);
}

#[test]
fn the_owner_can_let_the_mails_of_a_preview_out() {
    let server = Server::new(Mood::Good);
    let (mut desk, over) = desk(Stand::Set(Box::new(MailSettings { previews: Previews::Send, ..server.settings() })));
    desk.whose = Arc::new(|_| Whose::Preview);
    let mut app = App::ready(&desk);
    assert_eq!(app.mail("bob@example.net", "Subject: x\r\n\r\nhello\r\n"), "250 2.0.0 Ok: queued as 4XYZ\r\n");
    app.leave();
    assert_eq!((kinds(&over), server.heard(1).len()), (vec!["sent"], 1));
}

#[test]
fn an_app_that_begins_without_an_end_is_kept_from_the_mail_server() {
    let server = Server::new(Mood::Good);
    let (desk, _) = desk_of(&server);
    let mut app = App::ready(&desk);
    let answers: Vec<bool> = (0..112).map(|_| { let good = app.ask("MAIL FROM:<a@b.example>").starts_with("250 "); app.ask("RSET"); good }).collect();
    assert_eq!(answers.iter().filter(|good| **good).count(), 110, "ten recipients in one hour, and a hundred more");
    app.leave();
}

#[test]
fn a_mail_server_that_is_away_uses_up_no_hour() {
    let server = Server::new(Mood::Good);
    let (mut desk, _) = desk_of(&server);
    let is_away = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let seen = Arc::clone(&is_away);
    desk.away = Arc::new(move |_| seen.load(std::sync::atomic::Ordering::SeqCst).then(|| Fault::Away { step: Step::Connect, why: "no route".to_string() }));
    let mut app = App::ready(&desk);
    assert!((0..200).all(|_| app.ask("MAIL FROM:<a@b.example>").starts_with("451 ")));
    is_away.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(app.ask("MAIL FROM:<a@b.example>").starts_with("250 "));
    app.leave();
}

#[test]
fn a_text_that_takes_too_long_has_no_end() {
    let mut from: &[u8] = b"Subject: x\r\n\r\nhello\r\n.\r\n";
    let mut lines = Lines { from: &mut from, whole: true, left: MOST_MAIL, until: Instant::now() - Duration::from_secs(1) };
    assert!(matches!(lines.next(), Err(Broken::Gone)));
}

#[test]
fn the_words_of_the_mail_server_name_no_login_and_no_recipient() {
    let hidden = ["Shop-7", "anna"];
    assert_eq!(without("5.7.1 Sender rejected: not owned by user shop-7.", &hidden), "5.7.1 Sender rejected: not owned by user (hidden).");
    assert_eq!(without("5.1.1 <anna@example.net>: User unknown: ANNA", &hidden), "5.1.1 <(hidden)>: User unknown: (hidden)");
    assert_eq!(without("Joanna, größer als 5 MB", &hidden), "Joanna, größer als 5 MB");
    assert_eq!(without("auth failed (user=shop-7) for SHOP\\shop-7", &hidden), "auth failed ((hidden)) for (hidden)");
    assert_eq!(without("no such login SHOP\\seven", &["shop\\seven"]), "no such login (hidden)");
    assert_eq!(without("", &hidden), "");
}

/// What goes to the mail server for a text of an app.
fn passed(text: &[u8]) -> Result<String, &'static str> {
    struct Kept(Vec<u8>);
    impl Parts for Kept {
        fn part(&mut self, bytes: &[u8]) -> Result<(), Fault> {
            self.0.extend_from_slice(bytes);
            Ok(())
        }
    }
    let mut from = text;
    let mut lines = Lines { from: &mut from, whole: true, left: MOST_MAIL, until: Instant::now() + TEXT_WAIT };
    let mut kept = Kept(Vec::new());
    match pass(&mut lines, "blog@example.org", &mut kept) {
        Ok(()) => Ok(String::from_utf8(kept.0).unwrap()),
        Err(Broken::Gone) => Err("gone"),
        Err(Broken::TooLarge) => Err("too large"),
        Err(Broken::Form) => Err("form"),
        Err(Broken::Server(_)) => Err("server"),
    }
}

/// Two programs that see the end of a mail at different places would see two mails: the second one would be written by whoever filled in a
/// form of the site.
#[test]
fn no_text_ends_the_mail_before_its_end() {
    for inside in ["a\n.\nMAIL FROM:<x@y.example>\r\n", "a\n.\r\nMAIL FROM:<x@y.example>\r\n", "a\r\n.\nMAIL FROM:<x@y.example>\r\n", "a\r.\r\nMAIL FROM:<x@y.example>\r\n", "a\r\n.\r\r\nMAIL\r\n", "a\0\r\n.\0\r\nb\r\n"] {
        let out = passed(format!("Subject: x\r\n\r\n{inside}.\r\n").as_bytes()).unwrap();
        assert!(!out.contains("\r\n.\r\n") && !out.contains("\n.\n") && !out.contains("\n.\r"), "{inside:?} became {out:?}");
        assert!(out.split("\r\n").all(|line| !line.contains(['\r', '\n', '\0'])), "every line ends in the one way: {out:?}");
    }
    assert_eq!(passed(b"Subject: x\r\n\r\nno end\r\n"), Err("gone"));
}

#[test]
fn the_head_is_written_anew() {
    let head = |text: &str| passed(format!("{text}\r\n\r\nbody\r\n.\r\n").as_bytes()).unwrap().split_once("\r\n\r\nbody\r\n").unwrap().0.to_string();
    // The own sender, and one that nobody has, are no address for answers. One that is given stays.
    assert_eq!(head("From: blog@example.org"), "From: <blog@example.org>");
    assert_eq!(head("From: WordPress <wordpress@site.invalid>"), "From: \"WordPress\" <blog@example.org>");
    assert_eq!(head("Reply-To: c@d.example\r\nFrom: a@b.example"), "Reply-To: c@d.example\r\nFrom: <blog@example.org>");
    assert_eq!(head("From: a@b.example\r\nFrom: c@d.example"), "From: <blog@example.org>\r\nReply-To: <a@b.example>");
    // A field in two lines, a name in quotes, one in coded words and one in plain letters above ASCII.
    assert_eq!(head("From: \"A, \\\"B\\\"\"\r\n <a@b.example>"), "From: \"A, \\\"B\\\"\" <blog@example.org>\r\nReply-To: <a@b.example>");
    assert_eq!(head("From: =?utf-8?B?SsO8cmdlbg==?= <blog@example.org>"), "From: =?utf-8?B?SsO8cmdlbg==?= <blog@example.org>");
    assert_eq!(head("From: Jürgen <blog@example.org>"), "From: =?utf-8?B?SsO8cmdlbg==?= <blog@example.org>");
    // A name cannot bring an address or a field of its own, also not one that looks like a coded word.
    assert_eq!(head("From: =?x:ceo@bank.example;?= <blog@example.org>"), "From: \"=?x:ceo@bank.example;?=\" <blog@example.org>");
    assert_eq!(head("From: =?ceo@bank.example(?= <blog@example.org>"), "From: \"=?ceo@bank.example(?=\" <blog@example.org>");
    assert_eq!(head("From: =?utf-8?Q?ceo@bank.example;?= <blog@example.org>"), "From: \"=?utf-8?Q?ceo@bank.example;?=\" <blog@example.org>");
    assert_eq!(head("From: bank@bank.example, <x> <blog@example.org>"), "From: \"bank@bank.example, <x>\" <blog@example.org>");
    assert_eq!(head("Subject: x\r\n folded\r\nX-Own: 1"), "Subject: x\r\n folded\r\nX-Own: 1\r\nFrom: <blog@example.org>");
    // An id that the app made from the address that nobody has gets the host of the sender, everywhere in the same way. Every other one stays.
    assert_eq!(
        head("Message-ID: <1.a@site.invalid>\r\nReferences: <0@SITE.INVALID>\r\n <9@other.invalid>\r\nIn-Reply-To: no id\r\nFrom: a@site.invalid"),
        "Message-ID: <1.a@example.org>\r\nReferences: <0@example.org>\r\n <9@other.invalid>\r\nIn-Reply-To: no id\r\nFrom: <blog@example.org>"
    );
    assert_eq!(head("Message-Id: <1@site.invalid>\r\nFrom: blog@example.org"), "Message-Id: <1@site.invalid>\r\nFrom: <blog@example.org>");
    // A line that is no field ends the head, so nothing behind it is a field of ours.
    let out = passed(b"Subject: x\r\n.Bcc: a@b.example\r\nBcc: c@d.example\r\n\r\nbody\r\n.\r\n").unwrap();
    assert_eq!(out, "Subject: x\r\nFrom: <blog@example.org>\r\n\r\n.Bcc: a@b.example\r\nBcc: c@d.example\r\n\r\nbody\r\n");
    // No text at all.
    assert_eq!(passed(b"Subject: x\r\n.\r\n").unwrap(), "Subject: x\r\nFrom: <blog@example.org>\r\n\r\n");
}

#[test]
fn a_mail_that_is_too_large_is_refused_and_the_connection_goes_on() {
    assert_eq!(passed(format!("X: {}\r\n\r\n.\r\n", "a".repeat(MOST_LINE)).as_bytes()), Err("form"));
    assert_eq!(passed(format!("{}\r\n.\r\n", "X-A: aaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n".repeat(3_000)).as_bytes()), Err("form"));
    let line = format!("{}\r\n", "a".repeat(998));
    let many = MOST_MAIL / line.len() + 1;
    assert_eq!(passed(format!("Subject: x\r\n\r\n{}.\r\n", line.repeat(many)).as_bytes()), Err("too large"));
    let server = Server::new(Mood::Good);
    let (desk, over) = desk_of(&server);
    let mut app = App::ready(&desk);
    let long = format!("X: {}\r\n\r\nhello\r\n", "a".repeat(MOST_LINE + 10));
    assert!(app.mail("bob@example.net", &long).starts_with("554 5.6.0 "));
    assert!(app.mail("bob@example.net", "Subject: x\r\n\r\nhello\r\n").starts_with("250 "));
    app.leave();
    assert_eq!(kinds(&over), ["refused-here", "sent"]);
    let heard = server.heard(2);
    assert_eq!(heard.iter().filter(|text| text.contains("\r\n.\r\n")).count(), 1, "one of the two mails had an end");
}
