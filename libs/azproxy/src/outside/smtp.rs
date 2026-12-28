//! The mail door: what an app of a site speaks to, in the plain SMTP that every program for the web can speak. The runner passes a port of the
//! app's loopback on to it.
//!
//! The app signs in with a password that the proxy made. It never sees the mail server of the owner or its login: the proxy opens that
//! connection itself, for each mail, and says the sender of the settings, whatever sender the app has. A mail goes through in parts and is
//! never kept here. Its head is written anew: `From` is the sender of the settings with the name that the app gave, and another address the
//! app had there becomes `Reply-To`.
//!
//! A mail of a preview is read and goes nowhere, unless the owner wants it to ([`Previews`]). The app gets the same answers.
//!
//! The end of the mail is said to the mail server only when the app has said it to us. Until then the mail can be dropped, and nobody gets
//! half of it. After it nothing is tried a second time ([`Outcome::Unknown`]).

use std::{
    io::{self, BufRead, BufReader, Write},
    sync::Arc,
    time::{Duration, Instant},
};

use azrun::os::net::UnixStream;
use azlin_sdt::text::plain_words;
use azul_crypto::ct::ct_eq;

use super::{
    doors::{Caller, Whose},
    outcome::{Limit, No, Outcome, Reason},
    settings::{MailSettings, Previews, Stand},
};
use crate::{
    acme::unbase64,
    door::{self, Entered, Guest, Heard},
    edge::Rate,
    line::counts::{Counts, Who},
    visitor::{
        access::{mail_address, Mail},
        letter::{coded_words, is_address},
        mail::{Fault, Handing},
    },
};

/// The most bytes of one mail, with what is attached to it.
pub const MOST_MAIL: usize = 25 * 1024 * 1024;
/// The most bytes of the head of a mail, and of one of its lines.
const MOST_HEAD: usize = 64 * 1024;
const MOST_LINE: usize = 256 * 1024;
/// The most bytes of one command.
const MOST_COMMAND: usize = 2_048;
/// The recipients of one mail.
const MOST_RECIPIENTS: usize = 50;
/// The wrong passwords and the commands that are none, before the connection ends.
const MOST_WRONG: u32 = 3;
const MOST_BAD: u32 = 20;
/// The time in which an app signs in. Whoever else is on this loopback holds a place of the door for no longer.
const SIGN_IN: Duration = Duration::from_secs(15);
/// How long an app that is signed in may be silent, and how long its connection lives.
const SILENT: Duration = Duration::from_secs(120);
const LIFE: Duration = Duration::from_secs(1_800);
/// How long the text of one mail may take.
const TEXT_WAIT: Duration = Duration::from_secs(600);
/// So many more times than the recipients of its hour a site may begin a mail in one hour: each one is a login at the owner's mail server.
const MORE_BEGUN: u64 = 100;
/// The parts in which a text goes to the mail server.
const PART: usize = 32 * 1024;

/// How the door names itself.
static NAME: &str = "azproxy";

/// The text that says how the mail of the site stands, in the first line of the door: a program can ask without sending anything.
pub static READY: &str = "azl-mail=ready";
pub static NOT_SET_UP: &str = "azl-mail=not-set-up";
pub static UNREADABLE: &str = "azl-mail=unreadable";

/// One mail that is over: what the journal gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Over {
    /// The version of the site whose app had the mail.
    pub version: u64,
    /// The domains of the recipients that the mail server took, each once; the addresses are nobody's business here.
    pub domains: Vec<String>,
    pub recipients: usize,
    /// The recipients that were not taken.
    pub refused: usize,
    pub outcome: Outcome,
}

/// Whether a user name and a password are the ones of an app of this site: which one it is.
pub type Login = Arc<dyn Fn(&str, &str) -> Option<Caller> + Send + Sync>;

/// What the door needs. A test hands in its own.
#[derive(Clone)]
pub struct Desk {
    pub site: String,
    pub login: Login,
    pub stand: Arc<dyn Fn() -> Stand + Send + Sync>,
    /// Whose mail an app hands over at this moment. The deployment says it, and nothing that the app says or sends.
    pub(crate) whose: Arc<dyn Fn(Caller) -> Whose + Send + Sync>,
    /// What is known of a mail server that is not asked now, because it was not reached a moment ago.
    pub away: Arc<dyn Fn(&Mail) -> Option<Fault> + Send + Sync>,
    pub open: Arc<dyn Fn(&Mail) -> Result<Handing, Fault> + Send + Sync>,
    pub over: Arc<dyn Fn(&Over) + Send + Sync>,
    pub counts: Arc<Counts>,
    /// Milliseconds since 1970.
    pub now_ms: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// Where a mail goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Goes {
    /// To the mail server of the owner.
    Out,
    /// To nobody.
    Nowhere,
    /// Back to the app: nobody knows where it has to go.
    Back,
}

impl Goes {
    fn of(whose: Whose, previews: Previews) -> Goes {
        match (whose, previews) {
            (Whose::Site | Whose::Preview | Whose::NotKnown, Previews::Send) | (Whose::Site, Previews::Hold) => Goes::Out,
            (Whose::Preview, Previews::Hold) => Goes::Nowhere,
            (Whose::NotKnown, Previews::Hold) => Goes::Back,
        }
    }
}

/// The way of a mail that has begun.
enum Way {
    Out(Handing),
    /// The address of the last recipient is all that is kept.
    Nowhere { to: String },
}

impl Way {
    /// Whether the site has so many recipients left in this hour, and counts them. The mails that go nowhere use up nothing of it and have no
    /// limit: the app is to see nothing of all this.
    fn spend(&self, counts: &Counts, recipients: u64, hour: Rate, now_ms: u64) -> Result<(), Limit> {
        match self {
            Way::Out(_) => counts.spend("mail", recipients, &[(Who::Site, hour)], now_ms).map_err(|_| Limit::Hour),
            Way::Nowhere { .. } => Ok(()),
        }
    }

    fn recipient(&mut self, address: &str) -> Result<(), Fault> {
        match self {
            Way::Out(handing) => handing.recipient(address),
            Way::Nowhere { to } => {
                *to = address.to_string();
                Ok(())
            }
        }
    }

    fn text(&mut self) -> Result<(), Fault> {
        match self {
            Way::Out(handing) => handing.text(),
            Way::Nowhere { .. } => Ok(()),
        }
    }

    /// Says the end of the mail.
    fn end(self) -> Result<Outcome, Fault> {
        match self {
            Way::Out(handing) => handing.end().map(|answer| Outcome::Sent { answer }),
            Way::Nowhere { to } => Ok(Outcome::Held { to }),
        }
    }
}

/// A mail between its sender and its text.
struct Begun {
    version: u64,
    settings: Box<MailSettings>,
    way: Way,
    domains: Vec<String>,
    taken: usize,
    asked: usize,
    /// Why the last recipient was not taken.
    no: Option<Outcome>,
}

struct Session<'a> {
    desk: &'a Desk,
    guest: &'a Guest,
    reader: BufReader<&'a UnixStream>,
    out: &'a UnixStream,
    began: Instant,
    caller: Option<Caller>,
    begun: Option<Begun>,
}

/// Whether the connection goes on after a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    On,
    End,
}

/// So much in one hour.
#[must_use]
pub const fn hour_of(most: u64) -> Rate {
    Rate::new(most, 3_600)
}

/// Speaks with one app until it leaves.
pub fn serve(stream: &UnixStream, guest: &Guest, desk: &Desk) {
    if stream.set_read_timeout(Some(SIGN_IN)).and_then(|()| stream.set_write_timeout(Some(SILENT))).is_err() {
        return;
    }
    let mut session = Session { desk, guest, reader: BufReader::new(stream), out: stream, began: Instant::now(), caller: None, begun: None };
    // A connection that broke ends the session, wherever it was.
    let talked = session.talk();
    session.drop_mail();
    if let Err(error) = talked {
        // An app that says nothing for a while, or that is gone, is nothing to tell.
        if !matches!(error.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
            eprintln!("azproxy: {}: the connection of an app to the mail door broke: {error}", desk.site);
        }
    }
}

/// The address between the angle brackets of `MAIL FROM:<...>` and `RCPT TO:<...>`, and what follows it.
fn path<'a>(rest: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let rest = rest.trim_start();
    let head = rest.get(..word.len()).filter(|head| head.eq_ignore_ascii_case(word))?;
    let rest = rest[head.len()..].trim_start();
    match rest.strip_prefix('<') {
        Some(inner) => inner.split_once('>'),
        // Some programs leave the brackets out.
        None => Some(rest.split_once(' ').unwrap_or((rest, ""))),
    }
}

fn is_line(said: &[u8]) -> bool {
    said.last() == Some(&b'\n')
}

/// What a fault of the mail server means, for the app and for the log. Servers repeat the login of the owner and the name before the `@` of a
/// recipient in their words: neither is in the outcome.
fn outcome_of(fault: Fault, settings: &MailSettings, to: Option<&str>) -> Outcome {
    let name = to.and_then(|to| to.rsplit_once('@')).map(|(name, _)| name);
    let hidden: Vec<&str> = settings.server.user.as_deref().into_iter().chain(name).filter(|text| !text.is_empty()).collect();
    match fault {
        Fault::Refused { step, code, words } => Outcome::Refused(No::Server { step, code, words: without(&words, &hidden) }),
        other @ (Fault::Away { .. } | Fault::Unknown { .. }) => other.into(),
    }
}

/// The words without the ones that are for nobody, whatever the size of their letters.
fn without(words: &str, hidden: &[&str]) -> String {
    let is_name = |letter: char| letter.is_alphanumeric() || matches!(letter, '@' | '.' | '-' | '_' | '+' | '=' | '\\');
    let is_hidden = |word: &str| hidden.iter().any(|one| word.eq_ignore_ascii_case(one) || word.rsplit_once('@').is_some_and(|(name, _)| name.eq_ignore_ascii_case(one)));
    let mut out = String::with_capacity(words.len());
    let mut rest = words;
    while !rest.is_empty() {
        let end = rest.find(|letter| !is_name(letter)).unwrap_or(rest.len());
        let (word, more) = rest.split_at(end);
        // A point at the end belongs to the sentence.
        let bare = word.trim_end_matches('.');
        // `user=blog`, and `DOMAIN\blog` for the login `blog`.
        let last = bare.rsplit(['=', '\\']).next().unwrap_or(bare);
        if is_hidden(bare) || is_hidden(word) || is_hidden(last) {
            out.push_str("(hidden)");
            out.push_str(&word[bare.len()..]);
        } else {
            out.push_str(word);
        }
        let next = more.find(is_name).unwrap_or(more.len());
        out.push_str(&more[..next]);
        rest = &more[next..];
    }
    out
}

fn text_of(line: &[u8]) -> String {
    String::from_utf8_lossy(line).trim_end().to_string()
}

impl Session<'_> {
    fn say(&mut self, text: &str) -> io::Result<()> {
        self.out.write_all(format!("{text}\r\n").as_bytes())
    }

    fn hear(&mut self) -> io::Result<Heard> {
        let until = self.until();
        door::hear(&mut self.reader, MOST_COMMAND, until, is_line)
    }

    /// The end of this connection.
    fn until(&self) -> Instant {
        self.began + if self.caller.is_some() { LIFE } else { SIGN_IN }
    }

    fn talk(&mut self) -> io::Result<()> {
        let word = match (self.desk.stand)() {
            Stand::Set(_) => READY,
            Stand::NotSetUp => NOT_SET_UP,
            Stand::Unreadable { .. } => UNREADABLE,
        };
        // Another app on this computer may read this line: it does not say whose door this is.
        self.say(&format!("220 {NAME} ESMTP {word}"))?;
        let (mut wrong, mut bad) = (0, 0);
        loop {
            let line = match self.hear()? {
                Heard::Said(line) => text_of(&line),
                Heard::TooLong => return self.say("500 5.5.2 The line is too long"),
                Heard::Gone if Instant::now() > self.until() => return self.say("421 4.4.2 This connection is open for too long"),
                Heard::Gone => return Ok(()),
            };
            let (verb, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
            let go = match verb.to_ascii_uppercase().as_str() {
                "EHLO" => {
                    self.drop_mail();
                    let text = format!("250-{NAME}\r\n250-SIZE {MOST_MAIL}\r\n250-8BITMIME\r\n250 AUTH PLAIN LOGIN");
                    self.say(&text)?;
                    Go::On
                }
                "HELO" => {
                    self.drop_mail();
                    self.say(&format!("250 {NAME}"))?;
                    Go::On
                }
                "AUTH" => {
                    if self.sign_in(rest)? {
                        match self.guest.enter(self.out) {
                            Entered::In => {}
                            Entered::Full => return Ok(()),
                        }
                        self.say("235 2.7.0 Signed in")?;
                        Go::On
                    } else {
                        wrong += 1;
                        self.say("535 5.7.8 This is not the login of the mail door")?;
                        if wrong >= MOST_WRONG { Go::End } else { Go::On }
                    }
                }
                "MAIL" => self.sender(rest)?,
                "RCPT" => self.recipient(rest)?,
                "DATA" => self.text()?,
                "RSET" => {
                    self.drop_mail();
                    self.say("250 2.0.0 Forgotten")?;
                    Go::On
                }
                "NOOP" => {
                    self.say("250 2.0.0 Here")?;
                    Go::On
                }
                "QUIT" => {
                    self.drop_mail();
                    self.say("221 2.0.0 Good-bye")?;
                    Go::End
                }
                _ => {
                    bad += 1;
                    self.say("502 5.5.1 This door does not know the command")?;
                    if bad >= MOST_BAD { Go::End } else { Go::On }
                }
            };
            match go {
                Go::On => {}
                Go::End => return Ok(()),
            }
        }
    }

    /// `AUTH PLAIN` and `AUTH LOGIN`, with or without the first answer on the line. Whether it is the login of an app of this site.
    fn sign_in(&mut self, rest: &str) -> io::Result<bool> {
        let (kind, first) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
        let first = Some(first.trim().to_string()).filter(|first| !first.is_empty());
        let answer = |session: &mut Self, given: Option<String>, ask: &str| -> io::Result<Option<String>> {
            let text = match given {
                Some(text) => text,
                None => {
                    session.say(ask)?;
                    match session.hear()? {
                        Heard::Said(line) => text_of(&line),
                        Heard::TooLong | Heard::Gone => return Ok(None),
                    }
                }
            };
            Ok(unbase64(&text, false).and_then(|bytes| String::from_utf8(bytes).ok()))
        };
        let pair = match kind.to_ascii_uppercase().as_str() {
            "PLAIN" => answer(self, first, "334 ")?.and_then(|text| {
                let mut parts = text.splitn(3, '\0').skip(1);
                Some((parts.next()?.to_string(), parts.next()?.to_string()))
            }),
            "LOGIN" => {
                // "Username:" and "Password:".
                let user = answer(self, first, "334 VXNlcm5hbWU6")?;
                let password = answer(self, None, "334 UGFzc3dvcmQ6")?;
                user.zip(password)
            }
            _ => None,
        };
        self.caller = pair.and_then(|(user, password)| (self.desk.login)(&user, &password));
        if self.caller.is_some() {
            self.out.set_read_timeout(Some(SILENT))?;
        }
        Ok(self.caller.is_some())
    }

    /// Ends the mail that is on the way, with what became of it.
    fn close(&mut self, outcome: Outcome) {
        let Some(begun) = self.begun.take() else { return };
        (self.desk.over)(&Over { version: begun.version, domains: begun.domains, recipients: begun.taken, refused: begun.asked - begun.taken, outcome });
    }

    /// Ends a mail that did not begin, and tells the app why.
    fn no_mail(&mut self, version: u64, outcome: Outcome) -> io::Result<Go> {
        let reply = outcome.reply();
        (self.desk.over)(&Over { version, domains: Vec::new(), recipients: 0, refused: 0, outcome });
        self.say(&reply)?;
        Ok(Go::On)
    }

    /// The app forgets the mail before its text: when a recipient was refused, that is why.
    fn drop_mail(&mut self) {
        let Some(begun) = &mut self.begun else { return };
        let outcome = begun.no.take().unwrap_or(Outcome::GivenUp);
        self.close(outcome);
    }

    /// Says an outcome to the app and ends the mail with it.
    fn over(&mut self, outcome: Outcome) -> io::Result<Go> {
        let reply = outcome.reply();
        self.close(outcome);
        self.say(&reply)?;
        Ok(Go::On)
    }

    fn sender(&mut self, rest: &str) -> io::Result<Go> {
        let Some(caller) = self.caller else {
            self.say("530 5.7.0 Sign in first")?;
            return Ok(Go::On);
        };
        if self.begun.is_some() {
            self.say("503 5.5.1 One mail after the other")?;
            return Ok(Go::On);
        }
        let Some((_, parameters)) = path(rest, "FROM:") else {
            self.say("501 5.5.4 MAIL FROM:<address>")?;
            return Ok(Go::On);
        };
        let size = parameters.split_whitespace().find_map(|word| word.get(..5).filter(|head| head.eq_ignore_ascii_case("SIZE=")).and(word.get(5..)?.parse::<u64>().ok()));
        if size.is_some_and(|size| size > MOST_MAIL as u64) {
            return self.no_mail(caller.version, Outcome::LimitReached(Limit::Size));
        }
        let version = caller.version;
        let settings = match (self.desk.stand)() {
            Stand::Set(settings) => settings,
            Stand::NotSetUp => return self.no_mail(version, Outcome::NotSetUp),
            Stand::Unreadable { why } => return self.no_mail(version, Outcome::Unreadable { why }),
        };
        // A site whose hour is used up, and an app that begins one mail after the other, do not reach the mail server.
        let (hour, begins) = (hour_of(settings.per_hour), hour_of(settings.per_hour.saturating_add(MORE_BEGUN)));
        let now = (self.desk.now_ms)();
        let way = match Goes::of((self.desk.whose)(caller), settings.previews) {
            Goes::Nowhere => Way::Nowhere { to: String::new() },
            Goes::Back => return self.no_mail(version, Outcome::Changing),
            Goes::Out => {
                if self.desk.counts.is_full("mail", &Who::Site, hour, now) {
                    return self.no_mail(version, Outcome::LimitReached(Limit::Hour));
                }
                if let Some(fault) = (self.desk.away)(&settings.server) {
                    return self.no_mail(version, outcome_of(fault, &settings, None));
                }
                if self.desk.counts.spend("begun", 1, &[(Who::Site, begins)], now).is_err() {
                    return self.no_mail(version, Outcome::LimitReached(Limit::Hour));
                }
                match (self.desk.open)(&settings.server) {
                    Ok(handing) => Way::Out(handing),
                    Err(fault) => return self.no_mail(version, outcome_of(fault, &settings, None)),
                }
            }
        };
        self.begun = Some(Begun { version, settings, way, domains: Vec::new(), taken: 0, asked: 0, no: None });
        self.say("250 2.1.0 The sender is the one of this site")?;
        Ok(Go::On)
    }

    fn recipient(&mut self, rest: &str) -> io::Result<Go> {
        let Some(begun) = &mut self.begun else {
            self.say("503 5.5.1 MAIL comes first")?;
            return Ok(Go::On);
        };
        let Some((address, _)) = path(rest, "TO:") else {
            self.say("501 5.5.4 RCPT TO:<address>")?;
            return Ok(Go::On);
        };
        begun.asked += 1;
        let taken = if begun.asked > MOST_RECIPIENTS {
            Err(Outcome::LimitReached(Limit::Recipients))
        } else if !mail_address(address) {
            Err(Outcome::Refused(No::Door(Reason::Address)))
        } else {
            begun.way.recipient(address).map_err(|fault| outcome_of(fault, &begun.settings, Some(address)))
        };
        match taken {
            Ok(()) => {
                begun.taken += 1;
                let domain = address.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
                if !begun.domains.contains(&domain) {
                    begun.domains.push(domain);
                }
                self.say("250 2.1.5 Taken")?;
            }
            // The mail server is gone, and with it the mail.
            Err(outcome @ (Outcome::Away { .. } | Outcome::Unknown { .. })) => return self.over(outcome),
            Err(outcome) => {
                let reply = outcome.reply();
                begun.no = Some(outcome);
                self.say(&reply)?;
            }
        }
        Ok(Go::On)
    }

    fn text(&mut self) -> io::Result<Go> {
        let Some(mut begun) = self.begun.take() else {
            self.say("503 5.5.1 MAIL comes first")?;
            return Ok(Go::On);
        };
        if begun.taken == 0 {
            let outcome = begun.no.take().unwrap_or(Outcome::Refused(No::Door(Reason::Address)));
            self.begun = Some(begun);
            self.close(outcome);
            self.say("554 5.5.1 No recipient was taken")?;
            return Ok(Go::On);
        }
        let Begun { version, settings, mut way, domains, taken, asked, .. } = begun;
        let over = |desk: &Desk, outcome: Outcome| (desk.over)(&Over { version, domains: domains.clone(), recipients: taken, refused: asked - taken, outcome });
        if let Err(limit) = way.spend(&self.desk.counts, taken as u64, hour_of(settings.per_hour), (self.desk.now_ms)()) {
            let outcome = Outcome::LimitReached(limit);
            let reply = outcome.reply();
            over(self.desk, outcome);
            self.say(&reply)?;
            return Ok(Go::On);
        }
        if let Err(fault) = way.text() {
            let outcome = outcome_of(fault, &settings, None);
            let reply = outcome.reply();
            over(self.desk, outcome);
            self.say(&reply)?;
            return Ok(Go::On);
        }
        if let Err(error) = self.say("354 The mail, and a line with a point at its end") {
            over(self.desk, Outcome::GivenUp);
            return Err(error);
        }
        let mut lines = Lines { from: &mut self.reader, whole: true, left: MOST_MAIL, until: Instant::now() + TEXT_WAIT };
        let passed = pass(&mut lines, &settings.server.from, &mut way);
        let (outcome, go) = match passed {
            Ok(()) => (way.end().unwrap_or_else(|fault| outcome_of(fault, &settings, None)), Go::On),
            Err(why) => {
                // The mail server gets no end of this mail, so it throws it away.
                drop(way);
                let outcome = match why {
                    Broken::Gone => Outcome::GivenUp,
                    Broken::TooLarge => Outcome::LimitReached(Limit::Size),
                    Broken::Form => Outcome::Refused(No::Door(Reason::Form)),
                    Broken::Server(fault) => outcome_of(fault, &settings, None),
                };
                // The app hears the answer only after its own last line, so the rest is read and thrown away, up to a size.
                let go = if matches!(outcome, Outcome::GivenUp) { Go::End } else { lines.skip() };
                (outcome, go)
            }
        };
        let reply = outcome.reply();
        over(self.desk, outcome);
        self.say(&reply)?;
        Ok(go)
    }
}

/// The lines of a text that an app sends.
struct Lines<'a, R> {
    from: &'a mut R,
    /// The line before ended with CR LF: only then a point alone is the end.
    whole: bool,
    /// The bytes that the mail may still have.
    left: usize,
    /// The end of the time that it may take.
    until: Instant,
}

enum Got {
    /// A line without its end.
    Line(Vec<u8>),
    End,
}

/// Why a text did not reach its end.
enum Broken {
    /// The app left.
    Gone,
    TooLarge,
    Form,
    Server(Fault),
}

impl<R: BufRead> Lines<'_, R> {
    /// The next line. A program that writes only LF gets its lines ended as mail has them, and a CR or a zero byte inside a line is a space:
    /// two programs that see the end of a line at different places would see two mails where there is one.
    fn next(&mut self) -> Result<Got, Broken> {
        let mut line = match door::hear(self.from, MOST_LINE, self.until, is_line) {
            Ok(Heard::Said(line)) => line,
            Ok(Heard::TooLong) => {
                // What is left of the line is no line of its own, and no end.
                self.whole = false;
                return Err(Broken::Form);
            }
            Ok(Heard::Gone) | Err(_) => return Err(Broken::Gone),
        };
        line.pop();
        let ended = line.last() == Some(&b'\r');
        if ended {
            line.pop();
        }
        let end = self.whole && ended && line == b".";
        self.whole = ended;
        if end {
            return Ok(Got::End);
        }
        self.left = self.left.checked_sub(line.len() + 2).ok_or(Broken::TooLarge)?;
        for byte in &mut line {
            if matches!(*byte, b'\r' | 0) {
                *byte = b' ';
            }
        }
        if line == b"." {
            // It is not the end here, and it must not be one for the mail server.
            line.push(b'.');
        }
        Ok(Got::Line(line))
    }

    /// Reads the rest of a mail that goes nowhere.
    fn skip(&mut self) -> Go {
        self.left = MOST_MAIL;
        loop {
            match self.next() {
                // A line that is too long is read on in parts.
                Ok(Got::Line(_)) | Err(Broken::Form) => {}
                Ok(Got::End) => return Go::On,
                Err(Broken::Gone | Broken::TooLarge | Broken::Server(_)) => return Go::End,
            }
        }
    }
}

/// Reads the text of a mail and hands it over, with its head written anew. The end is not said here.
fn pass<R: BufRead>(lines: &mut Lines<'_, R>, sender: &str, to: &mut dyn Parts) -> Result<(), Broken> {
    let (mut head, mut size) = (Vec::<Vec<u8>>::new(), 0);
    let mut buffer = Vec::with_capacity(PART + 1024);
    // The first line that belongs to no field ends the head, also when the empty line before the text is missing.
    let first = loop {
        match lines.next()? {
            Got::End => break None,
            Got::Line(line) if line.is_empty() => break Some(Vec::new()),
            Got::Line(line) => {
                size += line.len() + 2;
                if size > MOST_HEAD {
                    return Err(Broken::Form);
                }
                if matches!(line.first(), Some(b' ' | b'\t')) && !head.is_empty() {
                    if let Some(field) = head.last_mut() {
                        field.extend_from_slice(b"\r\n");
                        field.extend_from_slice(&line);
                    }
                } else if name_of(&line).is_some() {
                    head.push(line);
                } else {
                    break Some(line);
                }
            }
        }
    };
    for field in rewritten(head, sender) {
        buffer.extend_from_slice(&field);
        buffer.extend_from_slice(b"\r\n");
    }
    buffer.extend_from_slice(b"\r\n");
    let Some(first) = first else { return to.part(&buffer).map_err(Broken::Server) };
    if !first.is_empty() {
        buffer.extend_from_slice(&first);
        buffer.extend_from_slice(b"\r\n");
    }
    loop {
        if buffer.len() >= PART {
            to.part(&buffer).map_err(Broken::Server)?;
            buffer.clear();
        }
        match lines.next()? {
            Got::Line(line) => {
                buffer.extend_from_slice(&line);
                buffer.extend_from_slice(b"\r\n");
            }
            Got::End => return to.part(&buffer).map_err(Broken::Server),
        }
    }
}

/// Where the parts of a text go.
trait Parts {
    fn part(&mut self, bytes: &[u8]) -> Result<(), Fault>;
}

impl Parts for Way {
    fn part(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        match self {
            Way::Out(handing) => handing.part(bytes),
            Way::Nowhere { .. } => Ok(()),
        }
    }
}

/// The name of the field that a line begins, in small letters; `None` for a line that begins none.
fn name_of(line: &[u8]) -> Option<String> {
    let name = &line[..line.iter().position(|byte| *byte == b':')?];
    let name = name.trim_ascii_end();
    let good = (1..=76).contains(&name.len()) && name[0].is_ascii_alphanumeric() && name.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    good.then(|| String::from_utf8_lossy(name).to_ascii_lowercase())
}

/// The fields of the mail as they go out. The ones that name another sender, or that a signature was made over, are left out.
fn rewritten(head: Vec<Vec<u8>>, sender: &str) -> Vec<Vec<u8>> {
    let mut from = None;
    let mut answers = false;
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(head.len() + 2);
    for field in head {
        match name_of(&field).unwrap_or_default().as_str() {
            "from" if from.is_none() => from = Some(String::from_utf8_lossy(&field[field.iter().position(|byte| *byte == b':').map_or(0, |at| at + 1)..]).into_owned()),
            "from" | "sender" | "return-path" | "bcc" | "resent-from" | "resent-sender" | "resent-bcc" | "dkim-signature" => {}
            name => {
                answers |= name == "reply-to";
                out.push(field);
            }
        }
    }
    let (name, address) = from.as_deref().map(parts_of).unwrap_or_default();
    // An address that ends with `.invalid` is one that nobody has: the app had no sender of its own.
    let nobody = address.rsplit_once('@').map(|(_, host)| host).filter(|host| host.to_ascii_lowercase().ends_with(".invalid"));
    if let (Some(nobody), Some((_, own))) = (nobody, sender.rsplit_once('@')) {
        for field in &mut out {
            if matches!(name_of(field).as_deref(), Some("message-id" | "in-reply-to" | "references")) {
                *field = with_host(std::mem::take(field), nobody, own);
            }
        }
    }
    out.push(if name.is_empty() { format!("From: <{sender}>") } else { format!("From: {name} <{sender}>") }.into_bytes());
    if !answers && !address.eq_ignore_ascii_case(sender) && is_address(&address) && nobody.is_none() {
        out.push(format!("Reply-To: <{address}>").into_bytes());
    }
    out
}

/// A field with ids of mails, `<1@site.invalid>`. The app made them from the address that nobody has, and what filters mails looks at the host: it
/// becomes the one of the sender. The ids of others stay.
fn with_host(field: Vec<u8>, nobody: &str, own: &str) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(&field) else { return field };
    let mut out = String::with_capacity(field.len());
    for id in text.split_inclusive('>') {
        match id.strip_suffix('>').and_then(|id| id.rsplit_once('@')) {
            Some((before, host)) if host.eq_ignore_ascii_case(nobody) => out.extend([before, "@", own, ">"]),
            Some(_) | None => out.push_str(id),
        }
    }
    out.into_bytes()
}

/// The name of a `From`, as it can stand in one again, and its address.
fn parts_of(value: &str) -> (String, String) {
    let value = plain_words(value, 900);
    let (name, address) = match value.rfind('<') {
        Some(at) => (value[..at].trim(), value[at + 1..].split('>').next().unwrap_or("")),
        None => ("", value.split('(').next().unwrap_or("")),
    };
    (shown(name), address.trim().to_string())
}

/// Whether this is a coded word of RFC 2047, `=?CHARSET?B?TEXT?=`, with nothing in it that means something in a list of addresses.
fn is_coded(word: &str) -> bool {
    let Some(inside) = word.strip_prefix("=?").and_then(|word| word.strip_suffix("?=")) else { return false };
    let mut parts = inside.split('?');
    let (Some(charset), Some(way), Some(text), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return false };
    let good = |part: &str, more: &[u8]| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || more.contains(&byte));
    good(charset, b"-_") && matches!(way, "B" | "b" | "Q" | "q") && good(text, b"!*+-/=_")
}

/// A name as a field takes it: in quotes, or coded when it has other letters than ASCII.
fn shown(name: &str) -> String {
    let quoted = name.len() >= 2 && name.starts_with('"') && name.ends_with('"');
    if name.is_empty() || (!quoted && name.split(' ').all(is_coded)) {
        return name.to_string();
    }
    let mut plain = String::with_capacity(name.len());
    let mut letters = if quoted { &name[1..name.len() - 1] } else { name }.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' if quoted => plain.extend(letters.next()),
            letter => plain.push(letter),
        }
    }
    if plain.is_ascii() {
        format!("\"{}\"", plain.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        coded_words(&plain)
    }
}

/// Whether two passwords are the same, in a time that says nothing about where they differ.
#[must_use]
pub fn same(one: &str, other: &str) -> bool {
    ct_eq(one.as_bytes(), other.as_bytes())
}

#[cfg(test)]
#[path = "smtp_test.rs"]
pub(super) mod tests;
