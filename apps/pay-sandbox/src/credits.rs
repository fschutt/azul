//! The token server's credits routes as a test stand-in, backed by the real ledger
//! (`azlin-credits`): `azci credits --url http://127.0.0.1:<port>/credits` runs end to end
//! against it.
//!
//! Routes under `/credits`: `GET /v1/credits/status?account=`, `POST /v1/credits/limit`,
//! `POST /v1/credits/topup`, `GET /v1/credits/topup/{id}`, `POST /v1/credits/redeem`; the
//! payer's TEST page `GET /pay/{id}` and its button `POST /pay/{id}`; dev switches
//! `POST /_dev/owner` (`{"device"}`: that device signs as an owner) and `POST /_dev/charge`
//! (`{"account","project","job","cost_micros"}`: a hold and its settle, as a cloud run).
//!
//! The stand-in takes the device header as given: it checks the presence of a signature, and
//! the token server checks the signature itself. A device of the owner list is
//! [`Actor::Owner`], every other caller [`Actor::Grant`].

use std::collections::{BTreeMap, BTreeSet};

use azlin_contract::{
    credits::{
        CreditsRefusal, CreditsStatus, LimitRequest, LimitWire, ProjectLimitWire, RedeemRequest, RunCostWire, TopupAnswer,
        TopupRequest, DEVICE_HEADER, SIGNATURE_HEADER,
    },
    Currency,
};
use azlin_credits::{
    Actor, Day, Event, Ledger, Limit, Micros, Outcome, Refusal, RowKind, Scope, Source, HOLD_FACTOR_KNOWN,
};
use serde_json::json;

use crate::{engine::Request, engine::Response, kit};

/// The most accounts, top-ups and owner devices the stand-in keeps.
const MOST: usize = 1000;
/// The latest charged runs a status lists.
const MOST_RUNS: usize = 20;
const SHAPE: &str = "Azlin credits (TEST)";

struct Topup {
    account: String,
    amount: Micros,
    paid: bool,
    redeemed: bool,
}

#[derive(Default)]
pub struct FakeCredits {
    ledgers: BTreeMap<String, Ledger>,
    runs: BTreeMap<String, Vec<RunCostWire>>,
    topups: BTreeMap<String, Topup>,
    owners: BTreeSet<String>,
    next: u64,
}

fn refusal(status: u16, code: &str, message: String) -> Response {
    Response::json(status, json!(CreditsRefusal { code: code.to_string(), message }))
}

fn bad(message: &str) -> Response {
    refusal(400, "bad_request", message.to_string())
}

impl FakeCredits {
    /// One request under `/credits`; `path` is the rest after the prefix.
    pub fn handle(&mut self, req: &Request<'_>, path: &str, base: &str, now: i64) -> Response {
        let today = Day::from_unix_ms(u64::try_from(now).unwrap_or(0).saturating_mul(1000));
        let method = req.method.to_ascii_uppercase();
        match (method.as_str(), path) {
            ("GET", "/v1/credits/status") => match req.query_param("account") {
                Some(account) => match self.ledger(&account, today) {
                    Ok(()) => Response::json(200, json!(self.status(&account, today))),
                    Err(r) => r,
                },
                None => bad("account is missing"),
            },
            ("POST", "/v1/credits/limit") => self.limit(req, today),
            ("POST", "/v1/credits/topup") => self.topup(req, base, today),
            ("POST", "/v1/credits/redeem") => self.redeem(req, today),
            ("POST", "/_dev/owner") => match req.json().get("device").and_then(|d| d.as_str()) {
                Some(d) if self.owners.len() < MOST => {
                    self.owners.insert(d.to_string());
                    Response::json(200, json!({"owners": self.owners.len()}))
                }
                _ => bad("device is missing"),
            },
            ("POST", "/_dev/charge") => self.charge(req, today),
            ("GET", p) if p.starts_with("/v1/credits/topup/") => self.topup_state(&p["/v1/credits/topup/".len()..], base),
            ("GET", p) if p.starts_with("/pay/") => self.pay_page(&p["/pay/".len()..]),
            ("POST", p) if p.starts_with("/pay/") => self.pay(&p["/pay/".len()..]),
            _ => Response::not_found(),
        }
    }

    fn ledger(&mut self, account: &str, today: Day) -> Result<(), Response> {
        if account.is_empty() || account.len() > 128 || !account.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(bad("account is 1 to 128 printable ASCII characters"));
        }
        if !self.ledgers.contains_key(account) {
            if self.ledgers.len() >= MOST {
                return Err(refusal(429, "full", "the sandbox holds the most accounts it keeps".to_string()));
            }
            let usd = Currency::parse("USD").map_err(|_| bad("currency"))?;
            self.ledgers.insert(account.to_string(), Ledger::new(usd, today));
        }
        Ok(())
    }

    fn apply(&mut self, account: &str, event: Event, today: Day) -> Result<Vec<azlin_credits::Row>, Response> {
        self.ledger(account, today)?;
        let Some(ledger) = self.ledgers.get_mut(account) else { return Err(Response::not_found()) };
        match ledger.apply(event, today) {
            Outcome::Applied(rows) => Ok(rows),
            Outcome::Repeat => Ok(Vec::new()),
            Outcome::Refused(r) => {
                let status = match r {
                    Refusal::Spend { .. } => 402,
                    Refusal::OwnerOnly { .. } => 403,
                    _ => 400,
                };
                let code = match r {
                    Refusal::Spend { .. } => "spend_limit",
                    Refusal::OwnerOnly { .. } => "owner_only",
                    _ => "refused",
                };
                Err(refusal(status, code, r.message(ledger.currency())))
            }
        }
    }

    fn actor(&self, req: &Request<'_>) -> Result<Actor, Response> {
        let device = req.header(DEVICE_HEADER).unwrap_or("");
        if req.header(SIGNATURE_HEADER).is_none_or(str::is_empty) || device.is_empty() {
            return Err(refusal(401, "unsigned", "the request carries no device signature".to_string()));
        }
        Ok(if self.owners.contains(device) { Actor::Owner } else { Actor::Grant })
    }

    fn source(&mut self, what: &str) -> Source {
        self.next += 1;
        Source(format!("{what}-{}", self.next))
    }

    fn limit(&mut self, req: &Request<'_>, today: Day) -> Response {
        let by = match self.actor(req) {
            Ok(by) => by,
            Err(r) => return r,
        };
        let Ok(body) = serde_json::from_slice::<LimitRequest>(req.body) else { return bad("the body is a LimitRequest") };
        let scope = body.project.clone().map_or(Scope::Account, Scope::Project);
        let limit = Limit { monthly: Micros(body.monthly_micros), on: body.on };
        let source = self.source("limit");
        match self.apply(&body.account, Event::SetLimit { source, scope, limit, by }, today) {
            Ok(_) => Response::json(200, json!(self.status(&body.account, today))),
            Err(r) => r,
        }
    }

    fn topup(&mut self, req: &Request<'_>, base: &str, today: Day) -> Response {
        if let Err(r) = self.actor(req) {
            return r;
        }
        let Ok(body) = serde_json::from_slice::<TopupRequest>(req.body) else { return bad("the body is a TopupRequest") };
        if let Err(r) = self.ledger(&body.account, today) {
            return r;
        }
        if body.amount_micros < 1_000_000 || self.topups.len() >= MOST {
            return bad("a top-up is at least 1.00");
        }
        self.next += 1;
        let id = format!("tu_{}", self.next);
        self.topups.insert(id.clone(), Topup { account: body.account, amount: Micros(body.amount_micros), paid: false, redeemed: false });
        self.topup_state(&id, base)
    }

    fn topup_state(&self, id: &str, base: &str) -> Response {
        let Some(t) = self.topups.get(id) else { return Response::not_found() };
        let answer = TopupAnswer {
            id: id.to_string(),
            url: format!("{base}/credits/pay/{id}"),
            state: if t.paid { "paid" } else { "open" }.to_string(),
            code: t.paid.then(|| format!("AZKT-{id}")),
        };
        Response::json(200, json!(answer))
    }

    fn pay_page(&self, id: &str) -> Response {
        let Some(t) = self.topups.get(id) else { return Response::not_found() };
        let body = format!(
            "<p>Top-up {} of {} (TEST)</p><form method=\"post\" action=\"/credits/pay/{}\"><button>Pay (TEST)</button></form>",
            kit::esc(id),
            kit::esc(&t.amount.short(azlin_credits::Round::Down)),
            kit::esc(id)
        );
        Response::html(200, kit::single("Credits top-up", SHAPE, &body, ""))
    }

    fn pay(&mut self, id: &str) -> Response {
        match self.topups.get_mut(id) {
            Some(t) => {
                t.paid = true;
                Response::html(200, kit::single("Paid", SHAPE, "<p>Paid (TEST). The app redeems the credits.</p>", ""))
            }
            None => Response::not_found(),
        }
    }

    fn redeem(&mut self, req: &Request<'_>, today: Day) -> Response {
        let Ok(body) = serde_json::from_slice::<RedeemRequest>(req.body) else { return bad("the body is a RedeemRequest") };
        let Some(id) = body.code.strip_prefix("AZKT-").map(str::to_string) else { return bad("the code is unknown") };
        let Some(t) = self.topups.get(&id) else { return bad("the code is unknown") };
        if !t.paid || t.account != body.account {
            return bad("the code is unknown");
        }
        let amount = t.amount;
        if !t.redeemed {
            if let Err(r) = self.apply(&body.account, Event::Deposit { source: Source(format!("redeem-{id}")), amount }, today) {
                return r;
            }
            if let Some(t) = self.topups.get_mut(&id) {
                t.redeemed = true;
            }
        }
        Response::json(200, json!(self.status(&body.account, today)))
    }

    fn charge(&mut self, req: &Request<'_>, today: Day) -> Response {
        let v = req.json();
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let (account, project, job) = (text("account"), text("project"), text("job"));
        let cost = Micros(v.get("cost_micros").and_then(|x| x.as_u64()).unwrap_or(0));
        let source = self.source("hold");
        let hold = Event::Hold { source, job: job.clone(), project: project.clone(), estimate: cost, factor: HOLD_FACTOR_KNOWN, min: Micros(1) };
        let rows = match self.apply(&account, hold, today) {
            Ok(rows) => rows,
            Err(r) => return r,
        };
        let Some(RowKind::Hold { hold, .. }) = rows.first().map(|r| r.kind.clone()) else { return bad("the hold was a repeat") };
        let source = self.source("settle");
        let charged = match self.apply(&account, Event::Settle { source, hold, cost }, today) {
            Ok(rows) => rows.first().map_or(cost, |r| r.amount),
            Err(r) => return r,
        };
        let runs = self.runs.entry(account.clone()).or_default();
        runs.insert(0, RunCostWire { job, project, cost_micros: charged.0, day: today.to_string() });
        runs.truncate(MOST_RUNS);
        Response::json(200, json!(self.status(&account, today)))
    }

    fn status(&self, account: &str, today: Day) -> Option<CreditsStatus> {
        let ledger = self.ledgers.get(account)?;
        let s = ledger.status(today);
        let wire = |v: &azlin_credits::LimitView| LimitWire { monthly_micros: v.limit.monthly.0, on: v.limit.on, used_micros: v.used.0 };
        Some(CreditsStatus {
            currency: s.currency.to_string(),
            month: s.month.to_string(),
            balance_micros: s.balance.0,
            held_micros: s.held.0,
            owed_micros: s.owed.0,
            available_micros: s.available.0,
            account: wire(&s.account),
            projects: s.projects.iter().map(|(name, v)| ProjectLimitWire { name: name.clone(), limit: wire(v) }).collect(),
            storage_writable: s.storage_writable,
            last_runs: self.runs.get(account).cloned().unwrap_or_default(),
        })
    }
}

#[cfg(test)]
#[path = "credits_test.rs"]
mod tests;
