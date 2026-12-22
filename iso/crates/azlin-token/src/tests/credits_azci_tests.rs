//! azci's credits client (`azul/libs/azci/src/credits.rs`, compiled into these tests as
//! `crate::azci_credits`) against this server's router, in process: what a person types, down to the
//! rows. Its own tests run here too. The four modules below stand in for the ones it names in its
//! crate; the clock is azci's own file.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use azlin_credits::testlist::{Net, Payment};

use crate::azci_credits::{parse, run, Ctx, Http, Signer};
use crate::credits_races_tests::{adds_up, world};
use crate::credits_world::Server;

#[allow(dead_code)]
#[rustfmt::skip] // azul's file, in azul's style
#[path = "../../../../../libs/azci/src/clock.rs"]
pub(crate) mod clock;

pub(crate) mod follow {
    use std::time::Duration;

    pub const STILL_RUNNING: u8 = 10;

    pub fn parse_timeout(text: &str) -> Result<(Duration, Option<String>), String> {
        let s = crate::clock::parse_span(text, false)
            .ok_or_else(|| format!("{text:?} is not a time"))?;
        Ok((Duration::from_secs(s.clamp(1, 86_400)), None))
    }
}

pub(crate) mod agent {
    pub struct Caller(bool);

    impl Caller {
        pub fn is_agent(&self) -> bool {
            self.0
        }
    }

    pub fn strict_from(var: &dyn Fn(&str) -> Option<String>) -> Caller {
        Caller(var("CLAUDECODE").is_some())
    }
}

/// HTTP over loopback, for the client's own test against the sandbox.
pub(crate) mod https {
    use std::io::{Read, Write};

    pub struct Call<'a> {
        pub method: &'a str,
        pub url: &'a str,
        pub headers: &'a [(&'a str, String)],
        pub body: Option<&'a [u8]>,
        pub seconds: u64,
        pub most: u64,
        pub redirects: u32,
    }

    pub struct Reply {
        pub status: u16,
        pub body: Vec<u8>,
    }

    pub fn send(c: &Call<'_>) -> Result<Reply, String> {
        let rest = c.url.strip_prefix("http://").ok_or("loopback only")?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        assert!(host.starts_with("127.0.0.1:") && c.redirects == 0, "{host}");
        let mut s = std::net::TcpStream::connect(host).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(std::time::Duration::from_secs(c.seconds)))
            .map_err(|e| e.to_string())?;
        let body = c.body.unwrap_or_default();
        let mut head = format!(
            "{} /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n",
            c.method,
            body.len()
        );
        for (k, v) in c.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        s.write_all(format!("{head}\r\n").as_bytes())
            .and_then(|()| s.write_all(body))
            .map_err(|e| e.to_string())?;
        let mut all = Vec::new();
        s.take(c.most)
            .read_to_end(&mut all)
            .map_err(|e| e.to_string())?;
        let at = all
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .ok_or("no head")?;
        let status = String::from_utf8_lossy(&all[..at])
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or("no status")?;
        Ok(Reply {
            status,
            body: all[at + 4..].to_vec(),
        })
    }
}

/// The client's transport: straight into the router.
struct Wire<'a> {
    server: &'a Server,
    now: &'a Cell<u64>,
}

impl Http for Wire<'_> {
    fn call(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), String> {
        let path = url
            .strip_prefix("https://token.example")
            .ok_or("another host")?;
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let r = self.server.handle(
            method,
            path,
            &headers,
            body.unwrap_or_default(),
            self.now.get(),
        );
        Ok((r.status, r.body))
    }
}

struct Key<'a>(&'a Net, char);

impl Signer for Key<'_> {
    fn device(&self) -> String {
        self.0.sign(self.1, b"").0
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        Ok(self.0.sign(self.1, message).1)
    }
}

/// Runs `azci credits <line>` on the machine `by`; `sleep` is what happens while it waits.
fn azci(
    net: &Net,
    server: &Server,
    by: char,
    line: &str,
    agent: bool,
    sleep: &dyn Fn(&[String]),
) -> (Result<u8, String>, Vec<String>) {
    let now = Cell::new(net.now);
    let lines = RefCell::new(Vec::<String>::new());
    let args = parse(
        &line
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>(),
    )
    .expect("a command");
    let now_s = || now.get();
    let wait = |d: Duration| {
        now.set(now.get() + d.as_secs());
        sleep(&lines.borrow());
    };
    let mut confirm = |_: &str| Some(true);
    let mut say = |l: &str| lines.borrow_mut().push(l.to_string());
    let key = Key(net, by);
    let mut ctx = Ctx {
        http: &Wire { server, now: &now },
        signer: Some(&key),
        account: net.account.clone(),
        base: "https://token.example".into(),
        agent,
        now_s: &now_s,
        sleep: &wait,
        confirm: &mut confirm,
        say: &mut say,
    };
    let code = run(&args, &mut ctx);
    (code, lines.into_inner())
}

#[test]
fn a_person_tops_up_runs_a_job_and_sees_its_cost() {
    let (mut net, server) = world(0);
    let paid = Cell::new(false);
    let payer = std::cell::RefCell::new(server.clone());
    let now = net.now + 5;
    let pays = |lines: &[String]| {
        let url = lines
            .iter()
            .find_map(|l| l.strip_prefix("Pay in the browser: "))
            .expect("a page");
        assert!(url.starts_with("https://checkout.stripe.com/"), "{url}");
        if !paid.replace(true) {
            let t = azlin_contract::credits::TopupAnswer {
                id: String::new(),
                url: url.into(),
                state: String::new(),
                code: None,
            };
            azlin_credits::testlist::World::payment(
                &mut *payer.borrow_mut(),
                &t,
                Payment::Paid,
                now,
            );
        }
    };
    let idle = |_: &[String]| {};
    let (code, lines) = azci(&net, &server, 'o', "topup 20 --method card", false, &pays);
    assert_eq!(code, Ok(0), "{lines:?}");
    assert_eq!(
        lines.last().map(String::as_str),
        Some("Balance 20.00 EUR, held 0.00, available 20.00")
    );
    net.now += 60;
    // an agent and a member raise nothing, whatever they say; the owner does
    assert_eq!(
        azci(&net, &server, 'o', "limit 20 --yes", true, &idle).0,
        Ok(2)
    );
    assert!(azci(&net, &server, 'm', "limit 20 --yes", false, &idle)
        .0
        .is_err_and(|e| e.contains("only an owner device")));
    assert_eq!(
        azci(&net, &server, 'o', "limit 20 --yes", false, &idle).0,
        Ok(0)
    );
    assert_eq!(net.status().account.monthly_micros, 20_000_000);
    let h = net.hold('o', "abc-defg-hij", 100).expect("a hold");
    let s = net.run(&h.hold, 40);
    assert_eq!(s.cost_micros, 40_000);
    let (code, lines) = azci(&net, &server, 'm', "", false, &idle);
    assert_eq!(code, Ok(0));
    assert_eq!(
        lines,
        [
            "Balance 19.96 EUR, held 0.00, available 19.96",
            "December: 0.04 of 20.00 EUR (account)",
            "December: 0.04 of 5.00 EUR (project azul)",
            "2026-12-19 job abc-defg-hij (azul): cost 0.04 EUR",
        ]
    );
    // the refusals of the server are what the person reads
    let (code, _) = azci(&net, &server, 'o', "topup 7", false, &idle);
    assert_eq!(code, Err("A top-up is 5, 10, 20, 50 or 100.".into()));
    let (code, _) = azci(&net, &server, 'o', "redeem AZKT-nothing", false, &idle);
    assert_eq!(code, Err("This code is unknown.".into()));
    adds_up(&server.db).expect("adds up");
}
