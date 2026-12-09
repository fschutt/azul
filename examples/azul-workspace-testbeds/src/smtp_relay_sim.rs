//! An SMTP relay on the loopback: the greeting, EHLO with its list, the login (PLAIN and LOGIN), the
//! mail dialogue, and the answers a real relay gives when something is wrong. It is the other end
//! of "Test the relay" and of the mail a server sends through a relay.
//!
//! Written from RFC 5321 (the dialogue and the reply codes), RFC 4954 (AUTH, the codes 235, 334,
//! 454, 530, 535) and RFC 3207 (STARTTLS). What it does: a configurable greeting code (220, 421,
//! 554), a list that offers or leaves out STARTTLS and AUTH, a user and a password, a login that
//! the relay answers with 454 ("try later"), a recipient that is accepted, deferred (451) or
//! refused (554), a relay that wants the login before any mail, and a port where nothing listens.
//! Every dialogue step is kept as an [`Event`]: a test reads what the relay saw, and that it saw no
//! mail when only a look was meant. The password is never kept, only whether it was right.
//!
//! Known deviations from a real relay: it speaks no TLS. It advertises STARTTLS when asked to, and
//! answers `454 TLS not available` if a client then asks for it; a login is accepted in the clear,
//! which a real relay refuses before STARTTLS. The mail is kept only as a size. There is no rate
//! limit, no greylisting and no queue. The ports of the relays (587, 465, 2525) are not honoured:
//! the simulator listens on one port the caller names.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread::JoinHandle,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine as _};

/// What the relay does with a recipient.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rcpt {
    Accept,
    /// A 4xx answer: the sender tries again later.
    Defer(u16, String),
    /// A 5xx answer: the sender gives up.
    Refuse(u16, String),
}

/// One step of a dialogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Connected,
    Ehlo(String),
    /// A login attempt: the user and whether the password was right (the password is not kept).
    Auth { user: String, ok: bool },
    MailFrom(String),
    RcptTo(String, u16),
    /// The bytes of the message.
    Data(usize),
    Quit,
}

#[derive(Clone)]
struct Config {
    greeting: u16,
    banner_delay_ms: u64,
    offers_starttls: bool,
    offers_auth: bool,
    user: String,
    password: String,
    auth_busy: bool,
    require_auth: bool,
    rcpt: Rcpt,
}

struct Shared {
    config: Config,
    events: Vec<Event>,
}

/// The relay. It listens until it is dropped.
pub struct SmtpRelaySim {
    addr: SocketAddr,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

/// The longest line the relay reads (RFC 5321 allows 512; a message line may be longer).
const MAX_LINE: u64 = 4096;

impl SmtpRelaySim {
    /// A relay that accepts the login `user` with `password`.
    ///
    /// # Panics
    ///
    /// When the loopback cannot be bound.
    #[must_use]
    pub fn start(user: &str, password: &str) -> SmtpRelaySim {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the loopback");
        listener.set_nonblocking(true).expect("non-blocking listener");
        let addr = listener.local_addr().expect("local address");
        let shared = Arc::new(Mutex::new(Shared {
            config: Config {
                greeting: 220,
                banner_delay_ms: 0,
                offers_starttls: true,
                offers_auth: true,
                user: user.to_string(),
                password: password.to_string(),
                auth_busy: false,
                require_auth: true,
                rcpt: Rcpt::Accept,
            },
            events: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared_for_thread, stop_for_thread) = (shared.clone(), stop.clone());
        let handle = std::thread::spawn(move || {
            while !stop_for_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let shared = shared_for_thread.clone();
                        std::thread::spawn(move || serve(stream, &shared));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        SmtpRelaySim { addr, shared, stop, handle: Some(handle) }
    }

    /// An address where nothing listens: a connection is refused at once, as at a closed port.
    ///
    /// # Panics
    ///
    /// When the loopback cannot be bound.
    #[must_use]
    pub fn closed_port() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind the loopback");
        let addr = listener.local_addr().expect("local address");
        drop(listener);
        addr
    }

    fn with<T>(&self, f: impl FnOnce(&mut Shared) -> T) -> T {
        f(&mut self.shared.lock().unwrap_or_else(PoisonError::into_inner))
    }

    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// The code of the greeting (220 is the good one; 421 is "busy", 554 is "no service").
    pub fn greeting(&self, code: u16) {
        self.with(|s| s.config.greeting = code);
    }

    /// The relay waits this long before it greets.
    pub fn banner_delay_ms(&self, ms: u64) {
        self.with(|s| s.config.banner_delay_ms = ms);
    }

    /// Whether the list of EHLO names STARTTLS.
    pub fn offer_starttls(&self, on: bool) {
        self.with(|s| s.config.offers_starttls = on);
    }

    /// Whether the list of EHLO names AUTH.
    pub fn offer_auth(&self, on: bool) {
        self.with(|s| s.config.offers_auth = on);
    }

    /// The login is answered with 454 (a temporary failure), right or wrong.
    pub fn auth_busy(&self, on: bool) {
        self.with(|s| s.config.auth_busy = on);
    }

    /// Whether a mail needs a login first (it does, as at every relay).
    pub fn require_auth(&self, on: bool) {
        self.with(|s| s.config.require_auth = on);
    }

    /// What the relay does with a recipient.
    pub fn recipients(&self, rcpt: Rcpt) {
        self.with(|s| s.config.rcpt = rcpt);
    }

    /// Everything the relay saw, in order.
    #[must_use]
    pub fn events(&self) -> Vec<Event> {
        self.with(|s| s.events.clone())
    }

    /// Whether any mail (MAIL FROM, RCPT TO, DATA) was started.
    #[must_use]
    pub fn saw_mail(&self) -> bool {
        self.events().iter().any(|e| matches!(e, Event::MailFrom(_) | Event::RcptTo(..) | Event::Data(_)))
    }

    /// The login attempts: user and whether it was right.
    #[must_use]
    pub fn logins(&self) -> Vec<(String, bool)> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Auth { user, ok } => Some((user, ok)),
                _ => None,
            })
            .collect()
    }
}

impl Drop for SmtpRelaySim {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn record(shared: &Mutex<Shared>, event: Event) {
    shared.lock().unwrap_or_else(PoisonError::into_inner).events.push(event);
}

fn config(shared: &Mutex<Shared>) -> Config {
    shared.lock().unwrap_or_else(PoisonError::into_inner).config.clone()
}

fn read_line(reader: &mut BufReader<TcpStream>) -> Option<String> {
    let mut line = String::new();
    let n = reader.by_ref().take(MAX_LINE).read_line(&mut line).ok()?;
    (n > 0).then(|| line.trim_end_matches(['\r', '\n']).to_string())
}

fn say(out: &mut TcpStream, text: &str) -> bool {
    out.write_all(format!("{text}\r\n").as_bytes()).is_ok()
}

fn serve(stream: TcpStream, shared: &Mutex<Shared>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(clone) = stream.try_clone() else { return };
    let (mut reader, mut out) = (BufReader::new(clone), stream);
    let cfg = config(shared);
    record(shared, Event::Connected);
    if cfg.banner_delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(cfg.banner_delay_ms));
    }
    let greeting = match cfg.greeting {
        220 => "220 relay.sim ESMTP ready".to_string(),
        code => format!("{code} relay.sim not available"),
    };
    if !say(&mut out, &greeting) || cfg.greeting != 220 {
        return;
    }
    let mut authed = false;
    let mut in_mail = false;
    while let Some(line) = read_line(&mut reader) {
        let upper = line.to_ascii_uppercase();
        let ok = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
            record(shared, Event::Ehlo(line.get(5..).unwrap_or_default().trim().to_string()));
            let mut list = vec!["250-relay.sim".to_string(), "250-SIZE 10485760".to_string()];
            if cfg.offers_starttls {
                list.push("250-STARTTLS".to_string());
            }
            if cfg.offers_auth {
                list.push("250-AUTH PLAIN LOGIN".to_string());
            }
            list.push("250 8BITMIME".to_string());
            say(&mut out, &list.join("\r\n"))
        } else if upper.starts_with("STARTTLS") {
            say(&mut out, "454 4.7.0 TLS not available")
        } else if upper.starts_with("AUTH PLAIN") {
            let token = match line.get(11..).map(str::trim).filter(|t| !t.is_empty()) {
                Some(t) => Some(t.to_string()),
                None => say(&mut out, "334 ").then(|| read_line(&mut reader)).flatten(),
            };
            let (user, pass) = token.as_deref().map(plain_credentials).unwrap_or_default();
            login(&mut out, shared, &cfg, &user, &pass, &mut authed)
        } else if upper.starts_with("AUTH LOGIN") {
            let user = say(&mut out, "334 VXNlcm5hbWU6").then(|| read_line(&mut reader)).flatten().map(|t| decode(&t)).unwrap_or_default();
            let pass = say(&mut out, "334 UGFzc3dvcmQ6").then(|| read_line(&mut reader)).flatten().map(|t| decode(&t)).unwrap_or_default();
            login(&mut out, shared, &cfg, &user, &pass, &mut authed)
        } else if upper.starts_with("MAIL FROM") {
            if cfg.require_auth && !authed {
                say(&mut out, "530 5.7.0 Authentication required")
            } else {
                record(shared, Event::MailFrom(line[9..].trim().trim_start_matches(':').trim().to_string()));
                in_mail = true;
                say(&mut out, "250 2.1.0 ok")
            }
        } else if upper.starts_with("RCPT TO") {
            if !in_mail {
                say(&mut out, "503 5.5.1 need MAIL first")
            } else {
                let to = line[7..].trim().trim_start_matches(':').trim().to_string();
                let (code, text) = match &cfg.rcpt {
                    Rcpt::Accept => (250, "2.1.5 ok".to_string()),
                    Rcpt::Defer(code, text) | Rcpt::Refuse(code, text) => (*code, text.clone()),
                };
                record(shared, Event::RcptTo(to, code));
                say(&mut out, &format!("{code} {text}"))
            }
        } else if upper.starts_with("DATA") {
            if !say(&mut out, "354 end with a line of one dot") {
                return;
            }
            let mut size = 0;
            while let Some(l) = read_line(&mut reader) {
                if l == "." {
                    break;
                }
                size += l.len() + 2;
            }
            record(shared, Event::Data(size));
            in_mail = false;
            say(&mut out, "250 2.0.0 queued")
        } else if upper.starts_with("RSET") {
            in_mail = false;
            say(&mut out, "250 2.0.0 ok")
        } else if upper.starts_with("NOOP") {
            say(&mut out, "250 2.0.0 ok")
        } else if upper.starts_with("QUIT") {
            record(shared, Event::Quit);
            let _ = say(&mut out, "221 2.0.0 bye");
            return;
        } else {
            say(&mut out, "500 5.5.2 command not recognized")
        };
        if !ok {
            return;
        }
    }
}

fn decode(text: &str) -> String {
    STANDARD.decode(text.trim()).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

/// The user and the password of an AUTH PLAIN token (`\0user\0password`; an authorisation name in
/// front of the first `\0` is allowed and ignored).
fn plain_credentials(token: &str) -> (String, String) {
    let text = decode(token);
    let mut parts = text.split('\0');
    let _authzid = parts.next();
    (parts.next().unwrap_or_default().to_string(), parts.next().unwrap_or_default().to_string())
}

fn login(out: &mut TcpStream, shared: &Mutex<Shared>, cfg: &Config, user: &str, pass: &str, authed: &mut bool) -> bool {
    let right = user == cfg.user && pass == cfg.password;
    record(shared, Event::Auth { user: user.to_string(), ok: right && !cfg.auth_busy });
    if cfg.auth_busy {
        return say(out, "454 4.7.0 Temporary authentication failure");
    }
    if right {
        *authed = true;
        say(out, "235 2.7.0 Authentication successful")
    } else {
        say(out, "535 5.7.8 Authentication credentials invalid")
    }
}

#[cfg(test)]
#[path = "smtp_relay_sim_test.rs"]
mod smtp_relay_sim_test;
