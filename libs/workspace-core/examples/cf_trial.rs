//! The DNS work of AzWorkspace once against the real Cloudflare, without a window: what the token may do, then one throw-away name is
//! added, changed and deleted with the same calls as "Advanced" of a domain and "Connect" of a page. At the end the zone has to be what it
//! was before, record for record, in the JSON of Cloudflare.
//!
//! `cf_trial --token-file FILE --domain example.org [--name azl-trial] [--write | --sweep]`
//!
//! Without `--write` it only reads. `--sweep` takes away what a trial left at its name that was cut off: only the records that a trial makes. The token is read from the file, goes to `curl` on its standard input, and is never printed. It works
//! on no other name than the trial's, and stops before the first write when that name has a record. The addresses are the ones that
//! are kept for documents (RFC 5737). The last line begins with `VERDICT`.

use std::{process::ExitCode, time::Duration};

use azlin_run_program::{Cap, Env, Input, Output, Program, Run, Time, Zeroizing, NETWORK, SYSTEM};
use azul_storage::transport::{CallLimits, HttpCall, HttpReply, Method, Transport};
use azworkspace_core::{
    cf_access::{check_token, token_of, TokenCheck, ZoneSeen},
    cf_records::{add, change, delete, list, AddEnd, ChangeEnd, DeleteEnd, NewRecord, RecordDraft, RecordKind, ZoneRecord},
    cloudflare::{Cloudflare, Endpoints, Zone},
    connect::{clean_host, Connector, Plan},
    limits::Limits,
    stalwart_plan::Secret,
};
use serde_json::Value;

const FIRST: &str = "192.0.2.10";
const SECOND: &str = "192.0.2.11";
const SERVERS: [&str; 2] = ["198.51.100.31", "198.51.100.32"];
const TEXT: &str = "azlin trial; \"quoted\" \\ end";
/// What every text of a trial holds, in whatever form Cloudflare gives it back.
const MARK: &str = "azlin trial";

/// Whether the trial makes a record like this one: its text, or an address that is kept for documents.
fn of_a_trial(record: &ZoneRecord) -> bool {
    let value = record.value();
    match record.record.kind.as_str() {
        "A" => [FIRST, SECOND, SERVERS[0], SERVERS[1]].contains(&value.as_str()),
        "TXT" => value.contains(MARK),
        _ => false,
    }
}

/// Sends a call with the `curl` of the computer. Everything of the call goes through its standard input, so no argument list holds the
/// token.
struct Curl;

/// A text as a value of a config file of curl.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r"))
}

impl Transport for Curl {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let budget = call.budget();
        let mut config = format!("url = {}\nrequest = {}\n", quoted(&call.url), call.method.as_str());
        for (name, value) in &call.headers {
            config.push_str(&format!("header = {}\n", quoted(&format!("{name}: {value}"))));
        }
        if !call.body.is_empty() {
            config.push_str(&format!("header = {}\n", quoted(&format!("Content-Type: {}", call.content_type))));
            config.push_str(&format!("data-raw = {}\n", quoted(std::str::from_utf8(&call.body).map_err(|_| "a body that is no text".to_string())?)));
        }
        let (seconds, most) = (budget.overall.as_secs().max(1), usize::try_from(budget.max_answer).unwrap_or(usize::MAX));
        // the first argument: no settings of the person count
        let words = ["--disable", "--silent", "--show-error", "--proto", "=https", "--write-out", "\n%{http_code}"].map(String::from);
        let limits = ["--max-time".to_string(), seconds.to_string(), "--max-filesize".to_string(), most.to_string(), "--config".to_string(), "-".to_string()];
        let ran = Run::new(Program::on_path("curl"), words.into_iter().chain(limits), Env::ours(&[SYSTEM, NETWORK]), Time::AtMost(Duration::from_secs(seconds + 5)))
            .input(Input::Bytes(Zeroizing::new(config.into_bytes())))
            // the status is behind the answer
            .out(Output::Kept(Cap::first(most.saturating_add(16))))
            .run()
            .map_err(|error| error.to_string())?;
        if !ran.went_well() {
            return Err(format!("curl {}: {}", ran.end, ran.err.text().trim()));
        }
        let said = ran.out.whole().map_err(|_| "the answer is too long")?;
        let at = said.iter().rposition(|byte| *byte == b'\n').ok_or("curl gave no status")?;
        let status = std::str::from_utf8(&said[at + 1..]).ok().and_then(|text| text.trim().parse().ok()).ok_or("curl gave no status")?;
        Ok(HttpReply { status, headers: Vec::new(), body: said[..at].to_vec() })
    }
}

/// Every record of the zone as Cloudflare writes it, one JSON text each. Read by itself, not with the code that is tried here.
fn snapshot(token: &Secret, zone: &Zone) -> Result<Vec<String>, String> {
    let mut all = Vec::new();
    for page in 1..=100_u32 {
        let call = HttpCall {
            method: Method::Get,
            url: format!("https://api.cloudflare.com/client/v4/zones/{}/dns_records?per_page=100&page={page}", zone.id),
            headers: vec![("Authorization".to_string(), format!("Bearer {}", token.expose()))],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits::listing(),
        };
        let reply = Curl.send(&call)?;
        let value: Value = serde_json::from_slice(&reply.body).map_err(|_| format!("status {} without JSON", reply.status))?;
        let list = value.get("result").and_then(Value::as_array).filter(|_| value["success"] == true).ok_or_else(|| format!("status {}: the records cannot be read", reply.status))?;
        all.extend(list.iter().map(Value::to_string));
        if u64::from(page) >= value["result_info"]["total_pages"].as_u64().unwrap_or(1) {
            all.sort();
            return Ok(all);
        }
    }
    Err("more than 10000 records".to_string())
}

struct Trial<'a> {
    cf: Cloudflare<'a>,
    zone: Zone,
    /// The whole trial name.
    host: String,
}

fn said(what: &str) {
    println!("ok      {what}");
}

fn expect(right: bool, what: &str, found: impl std::fmt::Debug) -> Result<(), String> {
    if right {
        said(what);
        Ok(())
    } else {
        Err(format!("{what}: {found:?}"))
    }
}

impl Trial<'_> {
    fn draft(&self, kind: RecordKind, value: &str) -> Result<NewRecord, String> {
        RecordDraft { kind, name: self.host.clone(), value: value.to_string(), priority: String::new() }.read(&self.zone.name).map_err(|fault| format!("{fault:?}"))
    }

    /// The records at the trial name, and only there.
    fn here(&self) -> Result<Vec<ZoneRecord>, String> {
        Ok(list(&self.cf, &self.zone.id).map_err(|words| words.to_string())?.into_iter().filter(|record| record.record.name == self.host).collect())
    }

    fn one(&self) -> Result<ZoneRecord, String> {
        let mut here = self.here()?;
        match (here.pop(), here.is_empty()) {
            (Some(record), true) => Ok(record),
            (found, _) => Err(format!("one record was expected at the name: {found:?} and {here:?}")),
        }
    }

    /// The sheet "Add DNS record", "Edit" and "Delete".
    fn by_hand(&self) -> Result<(), String> {
        let id = self.zone.id.as_str();
        let first = self.draft(RecordKind::A, FIRST)?;
        let end = add(&self.cf, id, &first, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, AddEnd::Added(_)), "A record added", &end)?;
        let made = self.one()?;
        expect(first.is(&made) && !made.record.proxied && !made.record.is_ours(), "the list shows it, without the proxy", &made)?;
        let end = add(&self.cf, id, &first, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, AddEnd::AlreadyThere(_)), "the same record is not added twice", &end)?;
        let alias = self.draft(RecordKind::Cname, "www.example.org")?;
        let end = add(&self.cf, id, &alias, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, AddEnd::Blocked(_)), "a CNAME beside it is refused here", &end)?;
        let second = self.draft(RecordKind::A, SECOND)?;
        let end = add(&self.cf, id, &second, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, AddEnd::Beside(_)), "a second address at the name is asked about first", &end)?;
        let end = change(&self.cf, id, &made, &second, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, ChangeEnd::Changed(_)), "A record changed", &end)?;
        let changed = self.one()?;
        expect(second.is(&changed) && (changed.record.ttl, changed.record.proxied, &changed.record.id) == (made.record.ttl, made.record.proxied, &made.record.id), "its value is new, its TTL and its proxy switch are as before", &changed)?;
        let end = delete(&self.cf, id, &made).map_err(|words| words.to_string())?;
        expect(matches!(end, DeleteEnd::ChangedElsewhere(_)), "what was shown before the change deletes nothing", &end)?;
        let end = delete(&self.cf, id, &changed).map_err(|words| words.to_string())?;
        expect(end == DeleteEnd::Deleted, "A record deleted", &end)?;
        let end = delete(&self.cf, id, &changed).map_err(|words| words.to_string())?;
        expect(end == DeleteEnd::Gone, "a second delete finds nothing", &end)?;
        let text = self.draft(RecordKind::Txt, TEXT)?;
        let end = add(&self.cf, id, &text, &[]).map_err(|words| words.to_string())?;
        expect(matches!(end, AddEnd::Added(_)), "TXT record added", &end)?;
        let made = self.one()?;
        expect(made.value() == TEXT, "its text comes back as it was typed", made.value())?;
        let end = delete(&self.cf, id, &made).map_err(|words| words.to_string())?;
        expect(end == DeleteEnd::Deleted, "TXT record deleted", &end)
    }

    /// The steps Token and Records of "Connect", and one record of them changed by hand.
    fn connect(&self) -> Result<(), String> {
        let addresses = SERVERS.iter().map(|address| address.parse().map_err(|_| "an address".to_string())).collect::<Result<Vec<_>, String>>()?;
        let plan = Plan::new(&self.host, &addresses).map_err(|words| words.to_string())?;
        let connector = Connector::new(&self.cf);
        let zone = connector.token(&plan).map_err(|stop| format!("{:?}: {}", stop.step, stop.words))?;
        expect(zone.name == self.zone.name, "Connect: the token opens the zone", &zone)?;
        let done = connector.records(&plan, &zone).map_err(|stop| format!("{:?}: {}", stop.step, stop.words))?;
        expect((done.created.len(), done.kept.len(), done.deleted.len()) == (2, 0, 0), "Connect: two A records added", &done)?;
        let done = connector.records(&plan, &zone).map_err(|stop| format!("{:?}: {}", stop.step, stop.words))?;
        expect((done.created.len(), done.kept.len(), done.deleted.len()) == (0, 2, 0), "Connect: a second time nothing is written", &done)?;
        let made = self.here()?.into_iter().next().ok_or("no record of Connect")?;
        let end = change(&self.cf, &self.zone.id, &made, &self.draft(RecordKind::A, SECOND)?, &[]).map_err(|words| words.to_string())?;
        let ChangeEnd::Changed(now) = &end else { return Err(format!("a record of Connect changed: {end:?}")) };
        expect((now.record.ttl, &now.record.comment) == (made.record.ttl, &made.record.comment), "a change by hand keeps the TTL and the comment", now)
    }

    /// Every record of a trial at the trial name goes. None was there before.
    fn sweep(&self) -> Result<(), String> {
        let mut stays = Vec::new();
        for record in self.here()?.into_iter().filter(of_a_trial) {
            let why = match delete(&self.cf, &self.zone.id, &record) {
                Ok(DeleteEnd::Deleted | DeleteEnd::Gone) => continue,
                Ok(end @ (DeleteEnd::ChangedElsewhere(_) | DeleteEnd::OfCloudflare | DeleteEnd::MayNot | DeleteEnd::Unsure)) => format!("{end:?}"),
                Err(words) => words.to_string(),
            };
            stays.push(format!("{} {}: {why}", record.record.kind, record.record.content));
        }
        if !stays.is_empty() {
            return Err(stays.join(", "));
        }
        let left = self.here()?;
        expect(left.is_empty(), &format!("nothing is left at {}", self.host), &left)
    }
}

/// What is done with the zone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Write,
    Sweep,
}

/// What the command line asks for.
struct Asked {
    token_file: String,
    domain: String,
    name: String,
    mode: Mode,
}

fn asked() -> Option<Asked> {
    let mut asked = Asked { token_file: String::new(), domain: String::new(), name: "azl-trial".to_string(), mode: Mode::Read };
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        match word.as_str() {
            "--token-file" => asked.token_file = words.next()?,
            "--domain" => asked.domain = words.next()?,
            "--name" => asked.name = words.next()?,
            "--write" if asked.mode == Mode::Read => asked.mode = Mode::Write,
            "--sweep" if asked.mode == Mode::Read => asked.mode = Mode::Sweep,
            _ => return None,
        }
    }
    (!asked.token_file.is_empty() && !asked.domain.is_empty() && !asked.name.is_empty()).then_some(asked)
}

fn run(asked: &Asked) -> Result<(), String> {
    // a name of its own below the domain: no star, not the domain itself
    let host = clean_host(&format!("{}.{}", asked.name.trim(), asked.domain.trim())).map_err(|words| words.to_string())?;
    let text = std::fs::read_to_string(&asked.token_file).map_err(|error| format!("the token file: {error}"))?;
    let token = Secret::new(token_of(&text).map_err(|_| "the file holds no token".to_string())?);
    let cf = Cloudflare::new(&Curl, token.clone(), Endpoints::production(), Limits::default());
    let check = check_token(&cf, &asked.domain).map_err(|words| words.to_string())?;
    let zone = match &check {
        TokenCheck::Unknown | TokenCheck::Inactive(_) => return Err(format!("the token does not work: {check:?}")),
        TokenCheck::Active { until, zone: ZoneSeen::NotListed } => return Err(format!("the token is valid ({until:?}) and does not list {}", asked.domain)),
        TokenCheck::Active { until, zone: ZoneSeen::Found { zone, read, change, extent } } => {
            println!("token   valid: {until:?}\nzone    {} ({})\nread    {read:?}\nchange  {change:?}\nmore    {extent:?}\nlist    {:?}", zone.name, zone.status, zone.permissions);
            zone.clone()
        }
    };
    if check.usable_zone().is_none() {
        return Err("the token may not work with the DNS records of the zone".to_string());
    }
    let before = snapshot(&token, &zone)?;
    said(&format!("the zone has {} records", before.len()));
    let trial = Trial { cf, host, zone };
    let there = trial.here()?;
    if asked.mode == Mode::Sweep {
        println!("found   {} records at {}", there.len(), trial.host);
        return trial.sweep();
    }
    expect(there.is_empty(), &format!("{} has no record", trial.host), &there)?;
    if asked.mode == Mode::Read {
        println!("only read: with --write the trial name is added, changed and deleted");
        return Ok(());
    }
    println!("note    if this is cut off, records can stay at {}: the same command with --sweep instead of --write deletes them", trial.host);
    let steps = trial.by_hand().and_then(|()| trial.connect());
    let swept = trial.sweep().map_err(|why| format!("records can still stand at {}, --sweep deletes them: {why}", trial.host));
    let same = snapshot(&token, &trial.zone)
        .map_err(|why| format!("the zone could not be read at the end: {why}"))
        .and_then(|after| expect(before == after, "the zone is what it was before, record for record", (before.len(), after.len())));
    let failed: Vec<String> = [steps, swept, same].into_iter().filter_map(Result::err).collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\nFAILED  "))
    }
}

fn main() -> ExitCode {
    let Some(asked) = asked() else {
        eprintln!("cf_trial --token-file FILE --domain example.org [--name azl-trial] [--write | --sweep]");
        return ExitCode::from(64);
    };
    match run(&asked) {
        Ok(()) => {
            println!("VERDICT green");
            ExitCode::SUCCESS
        }
        Err(why) => {
            println!("FAILED  {why}\nVERDICT red");
            ExitCode::FAILURE
        }
    }
}
