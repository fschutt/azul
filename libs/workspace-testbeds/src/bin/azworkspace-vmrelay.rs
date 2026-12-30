//! `azworkspace-vmrelay`: the outgoing-mail relay of Azlin Workspace against a REAL Stalwart on a computer you own, and the numbers of the reputation
//! panel against its real log.
//!
//! It signs in with the app's own SSH code, locks the server down, sets the mail server up (which does nothing on a computer that has it), and makes a
//! mailbox. Then it asks the real server these things, one after the other. Every check is a line that starts with `PASS` or `FAIL`. What the server said
//! follows as `  | text`.
//!
//! 1. The order of the app is carried out. The route, the strategy and the TLS strategy are read back with the host, the port and the rules of the order. A
//!    second order leaves no route of the first one.
//! 2. The mail goes through the relay and not past it. The relay is a simulator on the loopback (a real SMTP dialogue). Six relays are asked for: one that
//!    offers no STARTTLS, one that offers it and refuses it, one with a certificate nobody trusts, one that refuses the login, one that says 451 and 554 at
//!    the recipient, and one that takes the message. The relay must see EHLO and nothing more where TLS is not good: no MAIL FROM, no DATA, no login. The
//!    queue and the report that comes back to the mailbox say why, and the program prints both as the server writes them.
//! 3. The relay is switched off: the strategy has no rule for the domain, and no relay sees a connection from the next mail. That mail leaves directly, and
//!    the log says so.
//! 4. The order for the reputation (`Order::LookReputation`) counts the real log of the server, which has all of the above in it, and the lines that are
//!    counted are printed.
//! 5. The look at a relay (`mail_relay_probe`, the script with `openssl s_client`) is run through the same SSH against the TLS relays of the testbeds: a
//!    trusted certificate and a right login say Ready, a wrong login WrongPassword, a certificate nobody trusts TlsFailed, a relay without STARTTLS NoTls, a
//!    port where nothing listens PortBlocked.
//! 6. The DMARC reports: one aggregate report is mailed to `postmaster@<domain>` (the address the DNS line of the app names, which the server watches by
//!    default), and the order for the reputation adds it up.
//! 7. Somebody took the group `postmaster` away: a report is refused with 550, the look at the mail server names the group, the order for the set-up makes it
//!    again, and a report is taken.
//! 8. Somebody opened the administration to the outside: a program registers, the look names it, and the order for the set-up closes the address. A rule of
//!    the owner stays, also when the mail server was off.
//!
//! What this program does on purpose that the app does not:
//!
//! - The entry of the relay is made by hand, because `RelayEntry::new` refuses a loopback host and a port that is not 587, 465 or 2525. The relays of the
//!   testbeds are on the loopback at a port of the system's choosing. So the program has to run on the computer that it tries.
//! - The app cannot order a relay without a valid certificate. For the answers of the relay (a wrong login, 451, 554) this program sets a relay by hand that
//!   does not check the certificate (`allowInvalidCerts` is true), so that the dialogue after the handshake is what is seen.
//! - Case 2f sets one by hand that asks for STARTTLS without requiring it (`startTls` is `optional`), so that a relay without STARTTLS gets the message in
//!   the clear. Case 2g sets the level of the server's log to debug for one message, because that is the only level at which the server writes a line about
//!   a delivery without TLS, and sets it back.
//!
//! The computer is changed for real: the mail server runs on it, a queue is filled and emptied, the authority of the test relay is added to the system's
//! store of trusted authorities, and the log level is changed for a moment. Use a computer that is meant for it (a new virtual machine, a CI runner).

use std::{
    collections::{BTreeMap, BTreeSet},
    process::ExitCode,
    time::{Duration, Instant},
};

use azlin_orders::OsRng;
use azworkspace_core::{
    limits::Limits,
    mail_relay::RelayEntry,
    mail_relay_probe::{look_at_relay, RelayVerdict},
    mail_settings::Security,
    mail_setup::{MailOrders as _, MailServer},
    server_orders::{
        program::{self, Part, Stand},
        relays::{Active, OldRelays},
        watch::{DnsName, Done, Order, Reports, Reputation},
        Seen as Look,
    },
    ssh::Command,
    stalwart_plan::Secret,
    timing::{Pace as _, SystemPace},
};
use azworkspace_testbeds::{
    curl::Curl,
    hand_in::{hand_in, Handed},
    smtp_relay_sim::{Event as Seen, Rcpt, SmtpRelaySim},
    test_cert::TestPki,
    trial::{finish, Flag, Login, Place, Trial, Verdict, Way},
};
use serde_json::{json, Value};

const HELP: &str = "usage: azworkspace-vmrelay USER@HOST";

/// The login of every relay of the test, and the password the relay wants.
const RELAY_USER: &str = "relay-user";
const RELAY_PASSWORD: &str = "relay-password-of-the-test";

/// Where the mail of the test goes: nothing answers for this domain, so a mail that leaves the relay has nowhere to go.
const OUTSIDE: &str = "friend@outside.invalid";
const REPORTER: &str = "noreply-dmarc@reporter.example";

/// The log of the mail server, all days.
static LOG: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO sh -c "cat /var/log/stalwart/stalwart.log*""#);
/// Adds the authority on the standard input to those that the system trusts, as the owner of a private relay would do it.
static TRUST: Command = Command::fixed(
    r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO mkdir -p /usr/local/share/ca-certificates && $SUDO tee /usr/local/share/ca-certificates/azlin-relay-test.crt >/dev/null && $SUDO update-ca-certificates 2>&1"#,
);
/// Gives the computer an address of its own that is not the loopback (RFC 1918): the rule for the administration lets the loopback in.
static OWN_ADDRESS: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO ip address replace 10.99.0.1/32 dev lo && ip address show dev lo"#);
/// A program registers itself at that address, and the number of the answer is printed.
static REGISTER: Command = Command::fixed(
    r#"curl --disable --silent --insecure --noproxy "*" --max-time 30 --output /dev/null --write-out "%{http_code}" --header "Content-Type: application/json" --data-raw "{\"redirect_uris\":[\"http://127.0.0.1/cb\"],\"client_name\":\"vmrelay\",\"token_endpoint_auth_method\":\"none\"}" https://10.99.0.1/auth/register"#,
);
static STOP: Command = Command::fixed(r#"SUDO=; [ "$(id -u)" -eq 0 ] || SUDO="sudo -n"; $SUDO systemctl stop stalwart.service"#);

/// The real mail server, its administrator and the mailbox of the trial.
struct Server<'a> {
    trial: &'a Trial,
    admin: Login,
    login: Login,
    /// The number of the mailbox.
    account: String,
}

/// The settings about relays, as the mail server gives them back.
struct Back {
    routes: Vec<Value>,
    tls: Vec<Value>,
    strategy: Value,
}

fn list(mut answer: Value) -> Vec<Value> {
    match answer["list"].take() {
        Value::Array(list) => list,
        _ => Vec::new(),
    }
}

fn pretty(value: &Value) -> String {
    format!("{value:#}")
}

impl Server<'_> {
    fn ask(&self, method: &str, what: Value) -> Result<Value, String> {
        self.trial.call(&self.admin, method, what)
    }

    /// Changes settings, and tells the running mail server to take them up.
    fn change(&self, calls: Vec<(&str, Value)>) -> Result<(), String> {
        let reload = ("x:Action/set", json!({ "create": { "now": { "@type": "ReloadSettings" } } }));
        self.trial.calls(&self.admin, &calls.into_iter().chain([reload]).collect::<Vec<_>>()).map(|_| ())
    }

    fn settings(&self) -> Result<Back, String> {
        let all = json!({ "ids": null });
        Ok(Back {
            routes: list(self.ask("x:MtaRoute/get", all.clone())?),
            tls: list(self.ask("x:MtaTlsStrategy/get", all)?),
            strategy: list(self.ask("x:MtaOutboundStrategy/get", json!({ "ids": ["singleton"] }))?).pop().ok_or("no strategy")?,
        })
    }

    /// Every message in the queue with what the server keeps of it.
    fn queue(&self) -> Result<String, String> {
        let found = self.trial.calls(
            &self.admin,
            &[("x:QueuedMessage/query", json!({})), ("x:QueuedMessage/get", json!({ "#ids": { "resultOf": "0", "name": "x:QueuedMessage/query", "path": "/ids" } }))],
        )?;
        Ok(found.last().map(pretty).unwrap_or_default())
    }

    /// Takes every message out of the queue.
    fn clear_queue(&self) -> Result<(), String> {
        let found = self.ask("x:QueuedMessage/query", json!({}))?;
        match found["ids"].as_array() {
            Some(ids) if !ids.is_empty() => self.ask("x:QueuedMessage/set", json!({ "destroy": ids })).map(|_| ()),
            Some(_) | None => Ok(()),
        }
    }

    /// The mailbox sends one mail to an outside address.
    fn send_outside(&self) -> Result<(), String> {
        let account = &self.account;
        let found = self.trial.calls(
            &self.login,
            &[("Identity/get", json!({ "accountId": account, "ids": null })), ("Mailbox/get", json!({ "accountId": account, "ids": null, "properties": ["role"] }))],
        )?;
        let identity = found[0]["list"][0]["id"].as_str().ok_or("the mailbox has no identity")?;
        let folder = found[1]["list"].as_array().and_then(|all| all.iter().find(|one| one["role"] == "drafts")).and_then(|one| one["id"].as_str()).ok_or("no folder for drafts")?;
        let mail = json!({
            "mailboxIds": { folder: true },
            "from": [{ "email": self.login.user }],
            "to": [{ "email": OUTSIDE }],
            "subject": "azworkspace vmrelay",
            "bodyValues": { "text": { "value": "the mail of the relay test" } },
            "textBody": [{ "partId": "text", "type": "text/plain" }],
        });
        self.trial
            .calls(
                &self.login,
                &[
                    ("Email/set", json!({ "accountId": account, "create": { "mail": mail } })),
                    ("EmailSubmission/set", json!({ "accountId": account, "create": { "sent": { "emailId": "#mail", "identityId": identity } } })),
                ],
            )
            .map(|_| ())
    }

    /// The newest messages of the mailbox: the reports of the server come back here.
    fn mailbox(&self) -> Result<String, String> {
        let account = &self.account;
        let found = self.trial.calls(
            &self.login,
            &[
                ("Email/query", json!({ "accountId": account, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 6 })),
                (
                    "Email/get",
                    json!({
                        "accountId": account,
                        "#ids": { "resultOf": "0", "name": "Email/query", "path": "/ids" },
                        "properties": ["subject", "preview", "receivedAt"],
                    }),
                ),
            ],
        )?;
        Ok(found.last().map(pretty).unwrap_or_default())
    }

    /// The ids of the DMARC reports that the server keeps, in its own order.
    fn reports(&self) -> Result<Vec<String>, String> {
        let found = self.ask("x:DmarcExternalReport/query", json!({}))?;
        Ok(found["ids"].as_array().map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default())
    }

    fn log(&self) -> Result<String, String> {
        self.trial.text(LOG, &[]).map_err(|why| format!("the log: {why}"))
    }

    fn register(&self) -> Result<String, String> {
        self.trial.text(REGISTER, &[])
    }

    fn restart(&self) -> Result<(), String> {
        self.trial.mail(program::Order::Restart, &[]).map(|_| ()).map_err(|words| format!("restart: {words}"))
    }

    /// The level of the log.
    fn set_level(&self, level: &str) -> Result<(), String> {
        let tracers = list(self.ask("x:Tracer/get", json!({ "ids": null }))?);
        let id = tracers.iter().find(|one| one["@type"] == "Log").and_then(|one| one["id"].as_str()).ok_or_else(|| format!("no log in {tracers:?}"))?;
        self.change(vec![("x:Tracer/set", json!({ "update": { id: { "level": level } } }))])
    }
}

/// How many lines of the log are about `event`.
fn count(log: &str, event: &str) -> usize {
    log.lines().filter(|line| line.contains(&format!("({event})"))).count()
}

/// One DMARC aggregate report of `reporter.example` about `domain`: it says that `ip` sent `count` mails that failed both checks.
fn dmarc_report(domain: &str, ip: &str, count: u32) -> String {
    let now = SystemPace.now();
    let (begin, end, id) = (now - 86_400, now - 1, format!("azvmrelay-{now}-{}", ip.replace('.', "-")));
    format!(
        "From: {REPORTER}\nTo: postmaster@{domain}\nSubject: Report Domain: {domain} Submitter: reporter.example Report-ID: {id}\nMessage-ID: <{id}@reporter.example>\n\
        MIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=\"AZB\"\n\n\
        --AZB\nContent-Type: text/plain\n\nThis is a DMARC aggregate report.\n\
        --AZB\nContent-Type: text/xml; name=\"reporter.example!{domain}!{begin}!{end}.xml\"\n\
        Content-Disposition: attachment; filename=\"reporter.example!{domain}!{begin}!{end}.xml\"\n\n\
        <?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n\
        <feedback><report_metadata><org_name>reporter.example</org_name><email>{REPORTER}</email><report_id>{id}</report_id>\n\
        <date_range><begin>{begin}</begin><end>{end}</end></date_range></report_metadata>\n\
        <policy_published><domain>{domain}</domain><adkim>r</adkim><aspf>r</aspf><p>none</p><sp>none</sp><pct>100</pct></policy_published>\n\
        <record><row><source_ip>{ip}</source_ip><count>{count}</count>\n\
        <policy_evaluated><disposition>none</disposition><dkim>fail</dkim><spf>fail</spf></policy_evaluated></row>\n\
        <identifiers><header_from>{domain}</header_from></identifiers>\n\
        <auth_results><spf><domain>{domain}</domain><result>fail</result></spf></auth_results></record></feedback>\n\
        --AZB--\n"
    )
}

/// Waits until `done` is true or the seconds are over.
fn wait_until(seconds: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    done()
}

/// The events of `sim` after the first `mark`.
fn after(sim: &SmtpRelaySim, mark: usize) -> Vec<Seen> {
    sim.events().into_iter().skip(mark).collect()
}

fn has_mail(events: &[Seen]) -> bool {
    events.iter().any(|e| matches!(e, Seen::MailFrom(_) | Seen::RcptTo(..) | Seen::Data(_)))
}

fn has_login(events: &[Seen]) -> bool {
    events.iter().any(|e| matches!(e, Seen::Auth { .. }))
}

/// A relay entry made by hand for the relay of the testbeds on the loopback.
fn entry_for(domain: &str, port: u16, security: Security) -> RelayEntry {
    RelayEntry { domain: domain.to_string(), preset: None, host: "127.0.0.1".to_string(), port, security, username: RELAY_USER.to_string() }
}

/// How a relay that is set by hand is less strict than one of the app.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lax {
    /// The certificate is not checked.
    Certificate,
    /// The mail goes also without TLS.
    Tls,
}

/// Sets a relay on the loopback that the app would refuse.
fn set_by_hand(server: &Server<'_>, domain: &str, port: u16, password: &str, lax: Lax) -> Result<(), String> {
    let (name, any_certificate) = (format!("by-hand-{port}"), lax == Lax::Certificate);
    let start_tls = match lax {
        Lax::Certificate => "require",
        Lax::Tls => "optional",
    };
    let of_domain = json!({ "if": format!("sender_domain == '{domain}'"), "then": format!("'{name}'") });
    server.change(vec![
        ("x:MtaTlsStrategy/set", json!({ "create": { "new": { "name": name, "startTls": start_tls, "allowInvalidCerts": any_certificate } } })),
        ("x:MtaRoute/set", json!({ "create": { "new": {
            "@type": "Relay", "name": name, "host": "127.0.0.1", "port": port, "protocol": "smtp", "implicitTls": false, "allowInvalidCerts": any_certificate,
            "auth": { "@type": "Basic", "username": RELAY_USER, "secret": { "@type": "Value", "secret": password } },
        } } })),
        ("x:MtaOutboundStrategy/set", json!({ "update": { "singleton": {
            "route": { "match": { "0": { "if": "is_local_domain(rcpt_domain)", "then": "'local'" }, "1": of_domain }, "else": "'mx'" },
            "tls": { "match": { "0": of_domain }, "else": "'default'" },
        } } })),
    ])
}

/// A relay that offers no STARTTLS, settings that ask for STARTTLS but do not require it, and one mail through it. Returns the relay (it must stay up), and
/// what it saw.
fn send_in_the_clear(server: &Server<'_>, domain: &str) -> Result<(SmtpRelaySim, Vec<Seen>), String> {
    let sim = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim.offer_starttls(false);
    set_by_hand(server, domain, sim.port(), RELAY_PASSWORD, Lax::Tls)?;
    server.clear_queue()?;
    server.send_outside()?;
    wait_until(45, || sim.events().iter().any(|e| matches!(e, Seen::Data(_))));
    std::thread::sleep(Duration::from_secs(4));
    let events = sim.events();
    Ok((sim, events))
}

fn run(args: &[String]) -> Result<Verdict, String> {
    let place = Place::read(args, "vmrelay", &mut |_, _, _| Ok(Flag::Other))?;
    let limits = Limits::default();
    let mut v = Verdict::default();
    let trial = place.sign_in(Way::KeyFile)?;
    let spec = place.spec(None)?;
    let domain = spec.domain.clone();
    trial.lock_down()?;
    trial.set_up(&Curl, &spec, "the mail server")?;
    let login = trial.mailbox(&place.address())?;
    let server = Server { trial: &trial, admin: trial.administrator()?, account: trial.account(&login)?, login };

    // the mail of a local delivery, for the log
    let user = &server.login.user;
    let handed = hand_in(&place.host, "probe@example.net", user, &format!("From: probe@example.net\nTo: {user}\nSubject: azworkspace vmrelay local\n\nthe local mail of the test\n"))?;
    v.say(handed == Handed::Taken, format!("a mail to the mailbox itself is accepted by the real server: {handed:?}"));
    std::thread::sleep(Duration::from_secs(5));

    let secret = Secret::new(RELAY_PASSWORD);
    let set = |entries: &[&RelayEntry]| {
        let relays: Vec<Active<'_>> = entries.iter().copied().map(|entry| Active { entry, secret: &secret }).collect();
        trial.order(|server, known| server.set_relays(known, &relays, &mut OsRng)).map_err(|words| words.to_string())
    };

    // ---- 1. the order of the app ----
    println!("--- 1. the order on the real server");
    let sim_plain = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_plain.offer_starttls(false);
    let entry_plain = entry_for(&domain, sim_plain.port(), Security::Starttls);
    let taken = set(&[&entry_plain]);
    v.say(taken == Ok(OldRelays::Gone), format!("the server carries the order out ({taken:?})"));
    let back = server.settings()?;
    v.show("the strategy read back", &pretty(&back.strategy));
    let is_ours = |one: &&Value| one["name"].as_str().is_some_and(|name| name.starts_with("relay-"));
    let ours = |all: &[Value]| all.iter().filter(is_ours).cloned().collect::<Vec<_>>();
    let (route, tls) = (ours(&back.routes).pop().unwrap_or_default(), ours(&back.tls).pop().unwrap_or_default());
    let strategy = back.strategy.to_string();
    let names = |one: &Value| one["name"].as_str().is_some_and(|name| strategy.contains(&format!("'{name}'")));
    v.say(
        route["host"] == "127.0.0.1" && route["port"] == entry_plain.port && route["implicitTls"] == false && route["allowInvalidCerts"] == false,
        format!("the route holds the host, the port and the check of the certificate: {}", route["name"]),
    );
    v.say(strategy.contains(&format!("sender_domain == '{domain}'")) && names(&route), "the strategy holds the rule that sends the sender domain to the route");
    v.say(names(&tls), "the strategy holds the rule for the TLS strategy of the relay");
    v.say(tls["startTls"] == "require" && tls["allowInvalidCerts"] == false, format!("the TLS strategy of the relay requires STARTTLS and checks the certificate: {tls}"));
    let again = set(&[&entry_plain]);
    let back_again = server.settings()?;
    v.say(
        again == Ok(OldRelays::Gone) && ours(&back_again.routes).len() == ours(&back.routes).len() && back_again.routes.iter().all(|one| one["name"] != route["name"]),
        format!("a second order takes the route of the first one out ({again:?})"),
    );

    // ---- 2. the mail goes through the relay and not past it ----
    println!("--- 2a. a relay that offers no STARTTLS");
    server.clear_queue()?;
    let mark = sim_plain.events().len();
    server.send_outside()?;
    v.say(true, "the mailbox hands the mail to the real server");
    wait_until(45, || after(&sim_plain, mark).iter().any(|e| matches!(e, Seen::Ehlo(_))));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_plain, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::Connected)), "the real server connected to the relay (the route is used)");
    v.say(!has_mail(&events) && !has_login(&events), "the relay saw no MAIL FROM, no DATA and no login: nothing was sent unprotected");
    let queue = server.queue()?;
    v.show("the queue", &queue);
    std::thread::sleep(Duration::from_secs(8));
    let reports = server.mailbox()?;
    v.show("the newest messages of the mailbox (the report of the server comes back here)", &reports);
    let lower = format!("{queue}\n{reports}").to_lowercase();
    v.say(lower.contains("tls"), "the queue or the report that came back names the protection as the reason");

    println!("--- 2b. a relay that offers STARTTLS and then refuses it");
    server.clear_queue()?;
    sim_plain.offer_starttls(true);
    let mark = sim_plain.events().len();
    server.send_outside()?;
    wait_until(45, || after(&sim_plain, mark).iter().any(|e| matches!(e, Seen::Ehlo(_))));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_plain, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(!has_mail(&events) && !has_login(&events), "a relay that refuses STARTTLS sees no MAIL FROM, no DATA and no login");
    let queue = server.queue()?;
    v.show("the queue", &queue);

    println!("--- 2c. a relay with a certificate nobody trusts");
    let pki = TestPki::new(&["127.0.0.1", "localhost"])?;
    let sim_tls = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_tls.enable_tls(pki.server_config()?);
    let entry_tls = entry_for(&domain, sim_tls.port(), Security::Starttls);
    let taken = set(&[&entry_tls]);
    v.say(taken.is_ok(), format!("the order for the TLS relay is carried out ({taken:?})"));
    server.clear_queue()?;
    let mark = sim_tls.events().len();
    server.send_outside()?;
    wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
    std::thread::sleep(Duration::from_secs(6));
    let events = after(&sim_tls, mark);
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::StartTls)), "the real server asks for STARTTLS");
    v.say(!events.iter().any(|e| matches!(e, Seen::TlsEstablished)) && !has_login(&events) && !has_mail(&events), "the real server refuses the certificate: no handshake, no login, no mail");
    let queue = server.queue()?;
    v.show("the queue", &queue);

    // ---- 5. the look at the relay, from the server, over TLS ----
    println!("--- 5. the look at the relay (openssl s_client on the server)");
    let wrong = Secret::new("not-the-password");
    let look = |entry: &RelayEntry, secret: &Secret| look_at_relay(&*trial.ssh, &trial.target, entry, secret, &limits).map_err(|w| w.to_string());
    let untrusted = look(&entry_tls, &secret);
    v.say(matches!(untrusted, Ok(RelayVerdict::TlsFailed)), format!("a certificate nobody trusts says TlsFailed ({untrusted:?})"));
    v.say(sim_tls.logins().is_empty(), "the login was not tried over a connection with a certificate nobody trusts");
    sim_plain.offer_starttls(false);
    let no_starttls = look(&entry_plain, &secret);
    v.say(matches!(no_starttls, Ok(RelayVerdict::NoTls)), format!("a relay that offers no STARTTLS says NoTls ({no_starttls:?})"));
    let closed = entry_for(&domain, azul_testroom::CLOSED_PORT, Security::Starttls);
    let blocked = look(&closed, &secret);
    v.say(matches!(blocked, Ok(RelayVerdict::PortBlocked)), format!("a port where nothing listens says PortBlocked ({blocked:?})"));

    // the authority of the relay goes into the store of the system, as the owner of a private relay would do it
    println!("--- the authority of the test relay is trusted by the system");
    let trusted = trial.text(TRUST, pki.ca_pem.as_bytes());
    v.say(trusted.is_ok(), format!("the authority is in the store of the system: {trusted:?}"));
    let ready = look(&entry_tls, &secret);
    v.say(matches!(ready, Ok(RelayVerdict::Ready)), format!("a trusted certificate and a right login say Ready ({ready:?})"));
    let bad_login = look(&entry_tls, &wrong);
    v.say(matches!(bad_login, Ok(RelayVerdict::WrongPassword)), format!("a wrong login says WrongPassword ({bad_login:?})"));
    let sim_implicit = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    sim_implicit.enable_tls(pki.server_config()?);
    sim_implicit.implicit_tls(true);
    let entry_implicit = entry_for(&domain, sim_implicit.port(), Security::Tls);
    let implicit = look(&entry_implicit, &secret);
    v.say(matches!(implicit, Ok(RelayVerdict::Ready)), format!("TLS from the first byte says Ready ({implicit:?})"));
    v.say(!sim_tls.saw_mail() && !sim_implicit.saw_mail(), "no look sent a mail");

    // ---- 2d. the order of the app and the real server's trust ----
    println!("--- 2d. the relay is ordered and the real server decides about the certificate");
    server.clear_queue()?;
    let mark = sim_tls.events().len();
    let on = set(&[&entry_tls]);
    v.say(on.is_ok(), format!("the relay that is ready is ordered ({on:?})"));
    server.send_outside()?;
    wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
    std::thread::sleep(Duration::from_secs(8));
    let mut events = after(&sim_tls, mark);
    let mut trusted = events.iter().any(|e| matches!(e, Seen::TlsEstablished));
    v.show("what the relay saw", &format!("{events:?}"));
    if !trusted {
        println!("NOTE the real server did not take the authority from the store of the system; it is started again once to read the store");
        server.restart()?;
        server.clear_queue()?;
        let mark = sim_tls.events().len();
        server.send_outside()?;
        wait_until(45, || after(&sim_tls, mark).iter().any(|e| matches!(e, Seen::StartTls)));
        std::thread::sleep(Duration::from_secs(8));
        events = after(&sim_tls, mark);
        trusted = events.iter().any(|e| matches!(e, Seen::TlsEstablished));
        v.show("what the relay saw after the restart", &format!("{events:?}"));
    }
    println!("NOTE the real server {} the authority of the system's store for the relay", if trusted { "uses" } else { "does not use" });
    if trusted {
        v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "the message went through the relay: the relay saw the data");
        v.say(events.iter().any(|e| matches!(e, Seen::Auth { ok: true, .. })), "the real server logged in with the secret of the order");
    } else {
        v.say(!has_login(&events) && !has_mail(&events), "the real server keeps checking the certificate against its own list of authorities: nothing was sent");
    }
    v.show("the queue", &server.queue()?);

    // ---- 2e. what the queue says after a wrong login, a 4xx and a 5xx (the certificate is not checked) ----
    println!("--- 2e. the answers of a relay, read in the queue (the plan does not check the certificate here)");
    let mut kept: Vec<SmtpRelaySim> = Vec::new();
    let cases: [(&str, &str, Option<Rcpt>); 4] = [
        ("a wrong login", "a-wrong-password", None),
        ("a 4xx at the recipient", RELAY_PASSWORD, Some(Rcpt::Defer(451, "4.7.1 greylisted, try again later".to_string()))),
        ("a 5xx at the recipient", RELAY_PASSWORD, Some(Rcpt::Refuse(554, "5.7.1 sender address not verified".to_string()))),
        ("a relay that takes the mail", RELAY_PASSWORD, Some(Rcpt::Accept)),
    ];
    for (what, password_in_plan, rcpt) in cases {
        let sim = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
        sim.enable_tls(pki.server_config()?);
        if let Some(rcpt) = rcpt.clone() {
            sim.recipients(rcpt);
        }
        let taken = set_by_hand(&server, &domain, sim.port(), password_in_plan, Lax::Certificate);
        v.say(taken.is_ok(), format!("{what}: the settings are taken ({taken:?})"));
        if taken.is_err() {
            kept.push(sim);
            continue;
        }
        server.clear_queue()?;
        server.send_outside()?;
        wait_until(45, || sim.events().iter().any(|e| matches!(e, Seen::Auth { .. } | Seen::TlsEstablished | Seen::StartTls)));
        std::thread::sleep(Duration::from_secs(8));
        let events = sim.events();
        v.show(&format!("{what}: what the relay saw"), &format!("{events:?}"));
        match &rcpt {
            None => v.say(events.iter().any(|e| matches!(e, Seen::Auth { ok: false, .. })) && !has_mail(&events), "the real server logged in with a wrong secret and sent no mail"),
            Some(Rcpt::Defer(code, _)) => v.say(events.iter().any(|e| matches!(e, Seen::RcptTo(_, c) if c == code)) && !events.iter().any(|e| matches!(e, Seen::Data(_))), "the real server tried the recipient and the relay deferred it"),
            Some(Rcpt::Refuse(code, _)) => v.say(events.iter().any(|e| matches!(e, Seen::RcptTo(_, c) if c == code)) && !events.iter().any(|e| matches!(e, Seen::Data(_))), "the real server tried the recipient and the relay refused it"),
            Some(Rcpt::Accept) => v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "the relay took the message"),
        }
        v.show(&format!("{what}: the queue"), &server.queue()?);
        if matches!(rcpt, Some(Rcpt::Refuse(..))) {
            std::thread::sleep(Duration::from_secs(6));
            v.show(&format!("{what}: the newest messages of the mailbox"), &server.mailbox()?);
        }
        kept.push(sim);
    }

    // ---- 2f. TLS is asked for but not required: a relay that offers none gets the mail in the clear ----
    println!("--- 2f. STARTTLS is optional in the plan and the relay offers none");
    let (sim_clear, events) = send_in_the_clear(&server, &domain)?;
    v.show("what the relay saw", &format!("{events:?}"));
    v.say(events.iter().any(|e| matches!(e, Seen::Data(_))) && !events.iter().any(|e| matches!(e, Seen::StartTls)), "the message went to the relay in the clear, as the plan allowed");
    kept.push(sim_clear);

    // ---- 2g. the same, with the log at debug level: this is where the server names a delivery without TLS ----
    println!("--- 2g. the log at debug level names a delivery without TLS");
    const UNAVAILABLE: &str = "delivery.start-tls-unavailable";
    server.set_level("debug")?;
    let (sim_debug, events) = send_in_the_clear(&server, &domain)?;
    v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "a second message went to the relay in the clear");
    kept.push(sim_debug);
    if count(&server.log()?, UNAVAILABLE) == 0 {
        println!("NOTE the log level is not taken from a reload; the service is started again once");
        server.restart()?;
        let (sim_again, events) = send_in_the_clear(&server, &domain)?;
        v.say(events.iter().any(|e| matches!(e, Seen::Data(_))), "a third message went to the relay in the clear");
        kept.push(sim_again);
    }
    let log = server.log()?;
    v.say(count(&log, UNAVAILABLE) >= 1, format!("the log names the delivery without TLS ({} lines of {UNAVAILABLE})", count(&log, UNAVAILABLE)));
    v.show("a line as the server writes it", log.lines().rfind(|line| line.contains(UNAVAILABLE)).unwrap_or_default());
    server.set_level("info")?;

    // ---- 3. switched off ----
    println!("--- 3. the relay is switched off");
    let off = set(&[]);
    v.say(off.is_ok(), format!("the order without a relay is carried out ({off:?})"));
    let strategy = server.settings()?.strategy;
    v.show("the strategy read back", &pretty(&strategy));
    let strategy = strategy.to_string();
    v.say(!strategy.contains(&format!("sender_domain == '{domain}'")) && !strategy.contains("'relay-") && !strategy.contains("'by-hand"), "the strategy holds no rule for the domain any more");
    // no relay of the test may see a connection from now on: not the ones that are still up, and not the new one
    let sim_off = SmtpRelaySim::start(RELAY_USER, RELAY_PASSWORD);
    server.clear_queue()?;
    let sims: Vec<&SmtpRelaySim> = [&sim_plain, &sim_tls, &sim_implicit, &sim_off].into_iter().chain(kept.iter()).collect();
    let marks: Vec<usize> = sims.iter().map(|sim| sim.events().len()).collect();
    // the server looks for the MX records of the recipient's domain when it sends directly: the log counts it
    let lookups = || server.log().map(|log| count(&log, "delivery.mx-lookup-failed"));
    let lookups_before = lookups()?;
    server.send_outside()?;
    std::thread::sleep(Duration::from_secs(12));
    let touched = sims.iter().zip(&marks).filter(|(sim, mark)| sim.events().len() > **mark).count();
    v.say(touched == 0, format!("the mail did not go to any relay ({touched} of {} relays saw a connection)", sims.len()));
    v.show("the queue (the mail goes out directly, to a domain that does not exist)", &server.queue()?);
    let lookups_after = lookups()?;
    v.say(lookups_after > lookups_before, format!("the mail left directly: the server looked for the MX records of the recipient's domain ({lookups_before} lookups before, {lookups_after} after)"));

    // ---- 4. the log patterns against the real log ----
    println!("--- 4. the counts of the reputation panel against the real log");
    let log = server.log()?;
    let mut events: BTreeMap<&str, usize> = BTreeMap::new();
    for name in log.lines().filter_map(|line| line.split_once('(')?.1.split_once(')')).map(|(name, _)| name) {
        *events.entry(name).or_default() += 1;
    }
    v.show("the first lines of the real log", &log.lines().take(6).collect::<Vec<_>>().join("\n"));
    v.show("the names of the events, and how many lines each has", &format!("{events:?}"));
    println!("  | the lines of the events that are counted (all of them):");
    for line in log.lines().filter(|line| line.contains("(delivery.") || line.contains("(queue.")) {
        println!("  |   {}", line.chars().take(800).collect::<String>());
    }
    let about = DnsName::try_from(domain.clone()).map_err(|error| format!("{domain}: {error}"))?;
    let reputation = || -> Result<Reputation, String> {
        let order = Order::LookReputation { names: Vec::new(), domain: about.clone() };
        let Done::Reputation(found) = trial.order(|server, known| server.watch(known, order, &mut OsRng)).map_err(|words| words.to_string())? else {
            return Err("the answer of another order".to_string());
        };
        Ok(found)
    };
    let before = reputation()?;
    v.say(matches!(before.deliveries, Look::Known(_)), format!("the order counts the log ({:?})", before.deliveries));
    if let Look::Known(found) = before.deliveries {
        v.say(found.delivered >= 3, format!("the real log counts the delivered mail: the three that went through the relay ({} delivered)", found.delivered));
        v.say(found.deferred >= 4, format!("the real log counts the attempts that wait for another try: the 454, the certificate, the login and the 451 ({} deferred)", found.deferred));
        v.say(found.bounced >= 3, format!("the real log counts the mail that was refused for good: no STARTTLS, the 554 and the address that does not exist ({} bounced)", found.bounced));
        v.say(found.plain >= 1, format!("the real log counts the mail that went out without TLS ({} plain)", found.plain));
    }

    // ---- 6. the DMARC reports the server has read ----
    println!("--- 6. a DMARC report that comes in at postmaster@{} is read back", domain);
    let known_before = server.reports()?.len();
    let postmaster = format!("postmaster@{domain}");
    let report = |ip: &str, count: u32| hand_in(&place.host, REPORTER, &postmaster, &dmarc_report(&domain, ip, count));
    let keeps = |more: usize| wait_until(40, || server.reports().is_ok_and(|ids| ids.len() >= known_before + more));
    let reporter_ip = "198.51.100.23";
    let handed = report(reporter_ip, 7)?;
    v.say(handed == Handed::Taken, format!("postmaster@ takes the mail with the report: {handed:?}"));
    v.say(keeps(1), "the server keeps the report as an object (DmarcExternalReport)");
    // the order takes the first reports: the server must list the newest one first
    std::thread::sleep(Duration::from_secs(2));
    let second_ip = "198.51.100.24";
    let handed = report(second_ip, 3)?;
    v.say(handed == Handed::Taken, format!("postmaster@ takes a second report: {handed:?}"));
    v.say(keeps(2), "the server keeps the second report as well");
    let ids = server.reports()?;
    if let Some(first) = ids.first() {
        let kept = server.ask("x:DmarcExternalReport/get", json!({ "ids": [first] }))?;
        v.show("the report that the server lists first", &pretty(&kept));
        v.say(kept.to_string().contains(second_ip), format!("it is the newest one (the ids in the order of the server: {ids:?})"));
    }
    let after = reputation()?;
    match (&before.reports, &after.reports) {
        (Look::Known(old), Look::Known(new)) => {
            v.say(new.reports == old.reports + 2, format!("the order reads both reports ({} before, {} now)", old.reports, new.reports));
            v.say(new.unreadable == old.unreadable, format!("no report is left unread ({} before, {} now)", old.unreadable, new.unreadable));
            for (ip, count) in [(reporter_ip, 7), (second_ip, 3)] {
                // a computer that was used before has the reports of the runs before
                let of = |reports: &Reports| reports.senders.iter().find(|sender| sender.address.to_string() == ip).map_or((0, 0), |sender| (sender.messages, sender.passed));
                let (was, now) = (of(old), of(new));
                v.say(now.0 == was.0 + count && now.1 == was.1, format!("{ip} has {count} messages more, and none of them passed ({was:?} before, {now:?} now)"));
            }
        }
        (before, after) => v.say(false, format!("the order gives the sum of the reports ({before:?} before, {after:?} after)")),
    }

    // ---- 7. somebody took the group postmaster away ----
    println!("--- 7. the set-up looks at the group postmaster and puts it back");
    let mail = MailServer { orders: &trial, http: &Curl, spec: &spec };
    let look = || -> Result<Stand, String> { mail.look().map_err(|words| format!("look: {words}")) };
    let parts = |stand: &Stand| stand.differs.iter().map(|difference| difference.part).collect::<BTreeSet<Part>>();
    let stand = look()?;
    v.say(stand.differs.is_empty(), format!("the look finds the mail server as the app makes it ({:?})", stand.differs));
    let program::Program::Is(version) = stand.program else { return Err(format!("no mail server of the app: {:?}", stand.program)) };
    let host = DnsName::try_from(spec.mail_host.clone()).map_err(|error| format!("{}: {error}", spec.mail_host))?;
    // the order behind "Restore" in the app
    let restore = || -> Result<Stand, String> {
        match trial.mail(program::Order::SetUp { version, domain: about.clone(), host: host.clone() }, &[]) {
            Ok(program::Done::SetUp(stand)) => Ok(stand),
            Ok(other) => Err(format!("restore: the answer of another order: {other:?}")),
            Err(words) => Err(format!("restore: {words}")),
        }
    };
    let found = server.ask("x:Account/query", json!({ "filter": { "name": "postmaster" } }))?;
    v.say(found["ids"].as_array().is_some_and(|ids| ids.len() == 1), format!("the group postmaster is among the accounts ({})", found["ids"]));
    server.ask("x:Account/set", json!({ "destroy": found["ids"] }))?;
    let refused = report("198.51.100.25", 1)?;
    v.say(matches!(&refused, Handed::Refused(why) if why.starts_with("550")), format!("without the group the server refuses the mail of a report: {refused:?}"));
    v.say(parts(&look()?) == BTreeSet::from([Part::Postmaster]), format!("the look names the group ({:?})", look()?.differs));
    let stand = restore()?;
    v.say(stand.differs.is_empty(), format!("the order makes it again ({:?})", stand.differs));
    let accepted = report("198.51.100.26", 2)?;
    v.say(accepted == Handed::Taken, format!("the server takes the mail of a report again: {accepted:?}"));

    // ---- 8. somebody opened the administration to the outside ----
    println!("--- 8. the set-up closes the registration of programs");
    let address = trial.text(OWN_ADDRESS, &[])?;
    v.say(address.contains("10.99.0.1"), "the computer has an address that is not the loopback (the rule lets the loopback in)");
    let closed = server.register()?;
    v.say(closed == "404", format!("the server of the set-up knows no address to register at ({closed})"));
    let doors = |rule: Value| vec![("x:Http/set", json!({ "update": { "singleton": { "allowedEndpoints": rule } } }))];
    server.change(doors(json!({ "match": {}, "else": "200" })))?;
    let open = server.register()?;
    v.say(open == "201", format!("without the rule anybody registers a program ({open})"));
    v.say(parts(&look()?) == BTreeSet::from([Part::Doors]), format!("the look says it ({:?})", look()?.differs));
    let stand = restore()?;
    let after = server.register()?;
    v.say(stand.differs.is_empty() && after == "404", format!("after the order nobody does ({after})"));
    // the owner's own rule is his: it is neither reported nor replaced
    let own = json!({ "match": { "0": { "if": "starts_with(path, '/scim')", "then": "403" } }, "else": "200" });
    server.change(doors(own))?;
    let rule = || -> Result<String, String> { Ok(server.ask("x:Http/get", json!({ "ids": ["singleton"], "properties": ["allowedEndpoints"] }))?.to_string()) };
    let stand = restore()?;
    v.say(stand.differs.is_empty() && rule()?.contains("/scim"), "a rule of the owner is left alone");
    // also when the mail server does not run: the order starts it
    trial.text(STOP, &[])?;
    let stand = restore()?;
    let kept = rule()?;
    v.say(stand.differs.is_empty() && kept.contains("/scim") && !kept.contains("acme-challenge"), format!("and a set-up of a server that was off keeps it ({kept})"));
    server.change(doors(json!({ "match": {}, "else": "200" })))?;
    let stand = restore()?;
    v.say(stand.differs.is_empty() && !rule()?.contains("/scim"), "the rule of the app is back");
    server.clear_queue()?;
    Ok(v)
}

fn main() -> ExitCode {
    finish("vmrelay", HELP, run)
}
