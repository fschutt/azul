//! `azci credits`: the prepaid credits of the network this machine is in. Shows the balance and
//! the spend limits, starts a top-up in the system browser and redeems what it paid, and sets a
//! limit. The ledger is the token server's (`azlin-credits`); the wire types are
//! `azlin_contract::credits`.
//!
//! A request that changes something is signed with the device key of this machine; the server
//! maps a device of role `owner` in the signed device list to the owner, every other caller to an
//! app grant. A raise asks for a typed `yes` at a terminal, or `--yes`; an agent gets the owner
//! refusal here, before any request.
//!
//! Everything that reaches the network or the clock comes in through [`Ctx`], so the tests run
//! the whole command against a fake server.

use std::time::Duration;

use azlin_contract::{
    credits::{
        signed_message, CreditsRefusal, CreditsStatus, LimitRequest, LimitWire, RedeemRequest, TopupAnswer, TopupRequest,
        DEVICE_HEADER, SIGNATURE_HEADER, TIME_HEADER,
    },
    Currency,
};
use azlin_credits::{Micros, Month, Refusal, Round, Scope, MAX_LIMIT};

/// The token server, unless `--url` or [`URL_ENV`] names another.
pub const DEFAULT_URL: &str = "https://pay.azlin.io";
pub const URL_ENV: &str = "AZCI_CREDITS_URL";
/// The longest answer of the server that is read.
const MOST_ANSWER: u64 = 1 << 20;
/// How often a top-up asks whether it is paid, and how long it waits by default.
const POLL: Duration = Duration::from_secs(5);
const DEFAULT_WAIT_S: u64 = 900;
/// The longest code, project name and method id.
const MOST_WORD: usize = 128;
/// The latest runs `azci credits` lists.
const SHOWN_RUNS: usize = 5;

const USAGE: &str = "usage: azci credits [topup AMOUNT | limit AMOUNT | redeem CODE] [--project P] [--json] (azci credits --help)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verb {
    Show,
    Topup { amount: Micros, method: Option<String> },
    /// `amount` absent with `off`.
    Limit { amount: Option<Micros>, off: bool },
    Redeem { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub verb: Verb,
    pub project: Option<String>,
    pub json: bool,
    pub url: Option<String>,
    pub yes: bool,
    pub wait_s: u64,
}

/// Reads the words after `azci credits`.
pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut words = Vec::new();
    let mut out = Args { verb: Verb::Show, project: None, json: false, url: None, yes: false, wait_s: DEFAULT_WAIT_S };
    let mut method = None;
    let mut off = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().cloned().ok_or_else(|| format!("{flag} needs a value; {USAGE}"));
        match arg.as_str() {
            "--json" => out.json = true,
            "--yes" => out.yes = true,
            "--off" => off = true,
            "--project" => out.project = Some(word(&value("--project")?, "project")?),
            "--method" => method = Some(word(&value("--method")?, "method")?),
            "--url" => out.url = Some(value("--url")?),
            "--wait" => {
                let text = value("--wait")?;
                let (d, _) = crate::follow::parse_timeout(&text)?;
                out.wait_s = d.as_secs();
            }
            a if a.starts_with('-') => return Err(format!("{a}: unknown flag; {USAGE}")),
            _ => words.push(arg.clone()),
        }
    }
    out.verb = match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["show"] => Verb::Show,
        ["topup", amount] => {
            let amount = parse_amount(amount)?;
            if amount < Micros(1_000_000) {
                return Err("A top-up is at least 1.00.".to_string());
            }
            Verb::Topup { amount, method: method.take() }
        }
        ["limit"] if off => Verb::Limit { amount: None, off: true },
        ["limit", amount] if !off => {
            let amount = parse_amount(amount)?;
            if amount > MAX_LIMIT {
                return Err(format!("A limit is at most {}.", MAX_LIMIT.text(0, Round::Down)));
            }
            Verb::Limit { amount: Some(amount), off: false }
        }
        ["redeem", code] => Verb::Redeem { code: word(code, "code")? },
        _ => return Err(USAGE.to_string()),
    };
    if method.is_some() || (off && !matches!(out.verb, Verb::Limit { .. })) {
        return Err(USAGE.to_string());
    }
    Ok(out)
}

fn word(text: &str, what: &str) -> Result<String, String> {
    if text.is_empty() || text.len() > MOST_WORD || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(format!("The {what} is 1 to {MOST_WORD} printable ASCII characters."));
    }
    Ok(text.to_string())
}

/// `20`, `20.5`, `0.25`: at most six decimals.
pub fn parse_amount(text: &str) -> Result<Micros, String> {
    let bad = || format!("{text}: an amount is a number like 20 or 0.25");
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty() || whole.len() > 12 || frac.len() > 6 || !(whole.bytes().chain(frac.bytes())).all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let whole: u64 = whole.parse().map_err(|_| bad())?;
    let frac: u64 = if frac.is_empty() { 0 } else { format!("{frac:0<6}").parse().map_err(|_| bad())? };
    whole.checked_mul(1_000_000).and_then(|w| w.checked_add(frac)).map(Micros).ok_or_else(bad)
}

/// One HTTP exchange: status and body.
pub trait Http {
    fn call(&self, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String>;
}

/// The HTTP client of azci.
pub struct Real;

impl Http for Real {
    fn call(&self, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
        let call = crate::https::Call { method, url, headers, body, seconds: 30, most: MOST_ANSWER, redirects: 0 };
        let reply = crate::https::send(&call)?;
        Ok((reply.status, reply.body))
    }
}

/// The device key that signs a request.
pub trait Signer {
    fn device(&self) -> String;
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String>;
}

/// What the command reaches outside of itself.
pub struct Ctx<'a> {
    pub http: &'a dyn Http,
    pub signer: Option<&'a dyn Signer>,
    /// The account: the short id of the network.
    pub account: String,
    pub base: String,
    pub agent: bool,
    pub now_s: &'a dyn Fn() -> u64,
    pub sleep: &'a dyn Fn(Duration),
    /// Asks a person; `None` when nobody is at a terminal.
    pub confirm: &'a mut dyn FnMut(&str) -> Option<bool>,
    pub say: &'a mut dyn FnMut(&str),
}

/// Runs `azci credits ...`; the exit code: 0, 2 for a refusal, 9 for a spend refusal.
pub fn run(args: &Args, ctx: &mut Ctx) -> Result<u8, String> {
    match &args.verb {
        Verb::Show => {
            let status = status(ctx)?;
            if args.json {
                let text = serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?;
                (ctx.say)(&text);
            } else {
                for line in status_lines(&status, args.project.as_deref()) {
                    (ctx.say)(&line);
                }
            }
            Ok(0)
        }
        Verb::Limit { amount, off } => set_limit(args, *amount, *off, ctx),
        Verb::Topup { amount, method } => topup(args, *amount, method.clone(), ctx),
        Verb::Redeem { code } => {
            let body = serde_json::to_vec(&RedeemRequest { account: ctx.account.clone(), code: code.clone() }).map_err(|e| e.to_string())?;
            let status: CreditsStatus = request(ctx, "POST", "/v1/credits/redeem", Some(&body))?;
            (ctx.say)(&balance_line(&status));
            Ok(0)
        }
    }
}

fn status(ctx: &mut Ctx) -> Result<CreditsStatus, String> {
    let path = format!("/v1/credits/status?account={}", ctx.account);
    request(ctx, "GET", &path, None)
}

fn set_limit(args: &Args, amount: Option<Micros>, off: bool, ctx: &mut Ctx) -> Result<u8, String> {
    let now = status(ctx)?;
    let currency = Currency::parse(&now.currency).map_err(|_| format!("the server named the currency {:?}", now.currency))?;
    let current = match &args.project {
        Some(p) => now.projects.iter().find(|x| &x.name == p).map(|x| x.limit.clone()),
        None => Some(now.account.clone()),
    }
    .unwrap_or(LimitWire { monthly_micros: azlin_credits::DEFAULT_LIMIT.0, on: true, used_micros: 0 });
    let wanted = amount.unwrap_or(Micros(current.monthly_micros));
    let raises = off || (current.on && wanted.0 > current.monthly_micros);
    let scope = args.project.clone().map_or(Scope::Account, Scope::Project);
    if raises && ctx.agent {
        let refusal = Refusal::OwnerOnly { scope };
        (ctx.say)(&refusal.message(&currency));
        return Ok(refusal.exit_code());
    }
    if raises && !args.yes {
        let to = if off { "off".to_string() } else { format!("{} {}", wanted.short(Round::Down), currency) };
        let question = format!("Raise the limit of the {scope} from {} {currency} to {to}? Type yes:", Micros(current.monthly_micros).short(Round::Down));
        match (ctx.confirm)(&question) {
            Some(true) => {}
            Some(false) => {
                (ctx.say)("Limit unchanged.");
                return Ok(2);
            }
            None => return Err("A raise asks for a typed yes at a terminal; --yes gives it in a script.".to_string()),
        }
    }
    let body = LimitRequest { account: ctx.account.clone(), project: args.project.clone(), monthly_micros: wanted.0, on: !off };
    let body = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
    let after: CreditsStatus = request(ctx, "POST", "/v1/credits/limit", Some(&body))?;
    let lines = status_lines(&after, args.project.as_deref());
    for line in lines.iter().skip(1) {
        (ctx.say)(line);
    }
    Ok(0)
}

fn topup(args: &Args, amount: Micros, method: Option<String>, ctx: &mut Ctx) -> Result<u8, String> {
    let body = serde_json::to_vec(&TopupRequest { account: ctx.account.clone(), amount_micros: amount.0, method }).map_err(|e| e.to_string())?;
    let mut answer: TopupAnswer = request(ctx, "POST", "/v1/credits/topup", Some(&body))?;
    if !answer.url.starts_with("https://") && !answer.url.starts_with("http://127.0.0.1") {
        return Err(format!("the server answered a payment page that is not https: {:?}", answer.url));
    }
    (ctx.say)(&format!("Pay in the browser: {}", answer.url));
    let start = (ctx.now_s)();
    while answer.state == "open" {
        if (ctx.now_s)().saturating_sub(start) >= args.wait_s {
            (ctx.say)(&format!("Top-up {} still open after {}.", answer.id, crate::clock::span(args.wait_s)));
            return Ok(crate::follow::STILL_RUNNING);
        }
        (ctx.sleep)(POLL);
        let id = word(&answer.id, "top-up id")?;
        answer = request(ctx, "GET", &format!("/v1/credits/topup/{id}"), None)?;
    }
    match (answer.state.as_str(), answer.code) {
        ("paid", Some(code)) => {
            let body = serde_json::to_vec(&RedeemRequest { account: ctx.account.clone(), code }).map_err(|e| e.to_string())?;
            let status: CreditsStatus = request(ctx, "POST", "/v1/credits/redeem", Some(&body))?;
            (ctx.say)(&balance_line(&status));
            Ok(0)
        }
        (state, _) => {
            (ctx.say)(&format!("Top-up {} ended {state}; the balance is unchanged.", answer.id));
            Ok(2)
        }
    }
}

/// Sends one request: signed when a signer exists, the answer read as `T`, a refusal as its line.
fn request<T: serde::de::DeserializeOwned>(ctx: &mut Ctx, method: &str, path: &str, body: Option<&[u8]>) -> Result<T, String> {
    let url = format!("{}{path}", ctx.base.trim_end_matches('/'));
    let mut headers: Vec<(&str, String)> = vec![("accept", "application/json".to_string())];
    if body.is_some() {
        headers.push(("content-type", "application/json".to_string()));
    }
    if let Some(signer) = ctx.signer {
        let t = (ctx.now_s)();
        let signature = signer.sign(&signed_message(method, path, t, body.unwrap_or(&[])))?;
        headers.push((DEVICE_HEADER, signer.device()));
        headers.push((TIME_HEADER, t.to_string()));
        headers.push((SIGNATURE_HEADER, hex(&signature)));
    }
    let (code, bytes) = ctx.http.call(method, &url, &headers, body)?;
    if (200..300).contains(&code) {
        return serde_json::from_slice(&bytes).map_err(|e| format!("{method} {path}: the answer is unreadable: {e}"));
    }
    match serde_json::from_slice::<CreditsRefusal>(&bytes) {
        Ok(r) => Err(r.message),
        Err(_) => Err(format!("{method} {path}: the server answered {code}")),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn month_of(status: &CreditsStatus) -> String {
    let mut parts = status.month.split('-').map(|p| p.parse::<u32>().ok());
    match (parts.next().flatten(), parts.next().flatten()) {
        (Some(year), Some(month)) if (1..=12).contains(&month) => Month { year, month }.name().to_string(),
        _ => status.month.clone(),
    }
}

/// `Balance 17.42 USD, held 0.30, available 17.12`.
pub fn balance_line(s: &CreditsStatus) -> String {
    let mut line = format!(
        "Balance {} {}, held {}, available {}",
        Micros(s.balance_micros).short(Round::Down),
        s.currency,
        Micros(s.held_micros).short(Round::Up),
        Micros(s.available_micros).short(Round::Down)
    );
    if s.owed_micros > 0 {
        line.push_str(&format!(", owed {}", Micros(s.owed_micros).short(Round::Up)));
    }
    line
}

fn limit_line(month: &str, currency: &str, whose: &str, l: &LimitWire) -> String {
    let used = Micros(l.used_micros).short(Round::Up);
    if l.on {
        format!("{month}: {used} of {} {currency} ({whose})", Micros(l.monthly_micros).short(Round::Down))
    } else {
        format!("{month}: {used} {currency} ({whose}, limit off)")
    }
}

/// The lines of `azci credits`: the balance, the account's limit, the projects' limits (one
/// project with `--project`), storage when writes stopped, the latest charged runs.
pub fn status_lines(s: &CreditsStatus, project: Option<&str>) -> Vec<String> {
    let month = month_of(s);
    let mut out = vec![balance_line(s), limit_line(&month, &s.currency, "account", &s.account)];
    for p in s.projects.iter().filter(|p| project.is_none_or(|want| want == p.name)) {
        out.push(limit_line(&month, &s.currency, &format!("project {}", p.name), &p.limit));
    }
    if !s.storage_writable {
        out.push("Storage: read-only until a top-up or the next month".to_string());
    }
    for r in s.last_runs.iter().filter(|r| project.is_none_or(|want| want == r.project)).take(SHOWN_RUNS) {
        out.push(format!("{} job {} ({}): cost {} {}", r.day, r.job, r.project, Micros(r.cost_micros).short(Round::Up), s.currency));
    }
    out
}

/// The cost of a charged run, from the file `cost` of its job folder (`<micros> <currency>`,
/// written from the node's signed receipt): `cost 0.0123 USD`. Runs on own, team and external
/// nodes are free and have the file absent.
pub fn cost_text(job_dir: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(job_dir.join("cost")).ok()?;
    let (micros, currency) = text.trim().split_once(' ')?;
    let micros: u64 = micros.parse().ok()?;
    let currency = Currency::parse(currency).ok()?;
    Some(format!("cost {} {currency}", Micros(micros).short(Round::Up)))
}

/// The device key of this machine signs the requests (the build with the mesh).
#[cfg(feature = "mesh")]
pub struct DeviceKey(crate::mesh::net::keys::Identity);

#[cfg(feature = "mesh")]
impl DeviceKey {
    pub fn open() -> Result<DeviceKey, String> {
        let home = crate::mesh::net::util::Home::open()?;
        Ok(DeviceKey(crate::mesh::net::keys::load_or_create(&home)?))
    }
}

#[cfg(feature = "mesh")]
impl Signer for DeviceKey {
    fn device(&self) -> String {
        // the name that the account knows the machine by
        self.0.dial().to_string()
    }
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        crate::mesh::net::keys::sign(&self.0, azlin_contract::credits::SIGN_DOMAIN, message)
    }
}

/// The account of this machine: the short id of its network.
pub fn account() -> Result<String, String> {
    #[cfg(feature = "mesh")]
    if let Some((_, short)) = crate::mesh::net::network::own_network() {
        return Ok(short);
    }
    Err("Credits belong to a network: azci network create NAME makes one, azci join NAME joins one.".to_string())
}

/// `azci credits ...` with the real network, clock and terminal.
pub fn command(rest: &[String]) -> Result<u8, String> {
    use std::io::{BufRead, IsTerminal, Write};
    let args = parse(rest)?;
    let base = args.url.clone().or_else(|| std::env::var(URL_ENV).ok().filter(|v| !v.is_empty())).unwrap_or_else(|| DEFAULT_URL.to_string());
    #[cfg(feature = "mesh")]
    let key = DeviceKey::open()?;
    #[cfg(feature = "mesh")]
    let signer: Option<&dyn Signer> = Some(&key);
    #[cfg(not(feature = "mesh"))]
    let signer: Option<&dyn Signer> = None;
    let now_s = || crate::clock::now_ms() / 1000;
    let sleep = |d: Duration| std::thread::sleep(d);
    let mut confirm = |question: &str| {
        if !std::io::stdin().is_terminal() {
            return None;
        }
        eprint!("{question} ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok()?;
        Some(line.trim() == "yes")
    };
    let mut say = |line: &str| println!("{line}");
    let mut ctx = Ctx {
        http: &Real,
        signer,
        account: account()?,
        base,
        agent: caller_is_agent(&|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())),
        now_s: &now_s,
        sleep: &sleep,
        confirm: &mut confirm,
        say: &mut say,
    };
    run(&args, &mut ctx)
}

/// Whether an agent runs this command. The markers of an agent decide even when `AZCI_AGENT=off`
/// is set: an agent may not make itself the owner of the limit.
fn caller_is_agent(var: &dyn Fn(&str) -> Option<String>) -> bool {
    crate::agent::strict_from(var).is_agent()
}

#[cfg(test)]
#[path = "credits_test.rs"]
mod tests;
