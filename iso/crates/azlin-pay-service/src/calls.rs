//! The functions that a page or an app calls: each one is a request to the payments (`azlin_token`), and its answer.
//!
//! The answer has the status and the text of the payments, so an app reads the same words and refusals wherever it asks:
//!
//! ```text
//! POST /_azl/fn/pay.order  {"order": "ck_…"}
//! {"status": 200, "answer": "{\"status\":\"approved\",…}"}
//! ```

use azlin_fn::{Failed, Refused, Wrong};
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_regbase::AccountId;
use azlin_token::paid::{look, owed_to, redeem, voucher, Plans};
use azlin_token::pay_asks::SharedKey;
use azlin_token::settle::paper_of;
use azlin_token::{Request, Response, Service};
use serde_json::{json, Value};

/// The longest text of an answer (`output` in `azproxy.json`).
pub const MOST_ANSWER: usize = 60_000;

/// A field of the input that the server has checked against `azproxy.json`.
///
/// # Errors
///
/// It is not there, though `azproxy.json` of this site has to say that it is.
pub fn text<'a>(input: &'a Value, name: &str) -> Result<&'a str, Wrong> {
    input[name]
        .as_str()
        .ok_or_else(|| Failed(format!("the input has no {name}")))
}

/// An answer of the payments, as the page gets it.
///
/// # Errors
///
/// It is longer than an answer may be.
pub fn said(answer: &Response) -> Result<Value, Wrong> {
    let text = String::from_utf8_lossy(&answer.body);
    if text.len() > MOST_ANSWER {
        return Err(Failed(format!("an answer has {} bytes", text.len())));
    }
    Ok(json!({ "status": answer.status, "answer": text }))
}

/// Who asks: the app and its version, as `x-azlin-client` has it.
fn hello(input: &Value) -> Vec<(String, String)> {
    let named = input["client"].as_str().unwrap_or_default();
    if named.is_empty() {
        return Vec::new();
    }
    vec![(azlin_contract::CLIENT_HEADER.to_string(), named.to_string())]
}

fn get(path: String, query: Option<&str>, input: &Value) -> Request {
    Request {
        method: "GET".to_string(),
        path,
        query: query.map(str::to_string),
        headers: hello(input),
        body: Vec::new(),
        client_ip: None,
    }
}

fn post(path: String, body: Vec<u8>, input: &Value) -> Request {
    Request {
        method: "POST".to_string(),
        body,
        ..get(path, None, input)
    }
}

/// The number of an order, for the path of a request: nothing in it is a `/` or a `.`.
///
/// # Errors
///
/// It is no such number.
fn order(input: &Value) -> Result<&str, Wrong> {
    let order = text(input, "order")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    if order.is_empty() || !order.chars().all(plain) {
        return Err(Refused("This is no number of an order.".to_string()));
    }
    Ok(order)
}

/// `pay.offers`: what can be paid with, and how much it is (`{"say": "tier=1TB&country=DE"}`).
///
/// # Errors
///
/// The input lacks a field.
pub fn offers(input: &Value) -> Result<Request, Wrong> {
    let say = text(input, "say")?;
    Ok(get("/v1/checkout/options".to_string(), Some(say), input))
}

/// `pay.begin`: begins an order. Every order here is one for months of an account: the answer to its payment is tokens, and
/// no folder with a key of its own.
///
/// # Errors
///
/// The order is no JSON object.
pub fn begin(input: &Value) -> Result<Request, Wrong> {
    let mut wanted: Value = serde_json::from_str(text(input, "say")?).unwrap_or(Value::Null);
    let Some(fields) = wanted.as_object_mut() else {
        return Err(Refused("This is no order.".to_string()));
    };
    fields.insert("grant".to_string(), json!("period_tokens"));
    let mut request = post(
        "/v1/checkout".to_string(),
        wanted.to_string().into_bytes(),
        input,
    );
    if let Some(once) = input["once"].as_str() {
        // The same order sent twice, because the first answer got lost, is one order.
        let name = azlin_contract::IDEMPOTENCY_HEADER.to_string();
        request.headers.push((name, once.to_string()));
    }
    Ok(request)
}

/// `pay.order`: how an order stands.
///
/// # Errors
///
/// The input has no order.
pub fn see(input: &Value) -> Result<Request, Wrong> {
    Ok(get(format!("/v1/checkout/{}", order(input)?), None, input))
}

/// `pay.change`: another page to pay on, the end of an order, or the end of a plan.
///
/// # Errors
///
/// The input lacks a field.
pub fn change(input: &Value) -> Result<Request, Wrong> {
    let act = match text(input, "act")? {
        act @ ("surface" | "abandon" | "cancel" | "action") => act,
        act => return Err(Failed(format!("{act} is not in azproxy.json"))),
    };
    let path = format!("/v1/checkout/{}/{act}", order(input)?);
    let say = input["say"].as_str().unwrap_or("{}");
    Ok(post(path, say.as_bytes().to_vec(), input))
}

/// `pay.tokens`: the keys that sign tokens, or with `say` the tokens of an order. The app hides each one before it is signed, so
/// nobody can say later which order paid for which account.
#[must_use]
pub fn tokens(input: &Value) -> Request {
    match input["say"].as_str() {
        None => get("/v1/tokens/keys".to_string(), None, input),
        Some(say) => post(
            "/v1/tokens/issue".to_string(),
            say.as_bytes().to_vec(),
            input,
        ),
    }
}

/// `pay.credits`: the credits of the machines that build (`{"act": "get", "way": "/v1/credits/status?account=…", "signed": …}`).
///
/// # Errors
///
/// The way leads somewhere else.
pub fn credits(input: &Value) -> Result<Request, Wrong> {
    let way = text(input, "way")?;
    let (path, query) = way
        .split_once('?')
        .map_or((way, None), |(path, query)| (path, Some(query)));
    if !path.starts_with("/v1/credits/") || path.contains("..") {
        return Err(Refused("This is no question about credits.".to_string()));
    }
    let mut request = match text(input, "act")? {
        "post" => {
            let say = input["say"].as_str().unwrap_or_default();
            post(path.to_string(), say.as_bytes().to_vec(), input)
        }
        _ => get(path.to_string(), None, input),
    };
    request.query = query.map(str::to_string);
    for (field, header) in [
        ("device", azlin_contract::credits::DEVICE_HEADER),
        ("time", azlin_contract::credits::TIME_HEADER),
        ("signed", azlin_contract::credits::SIGNATURE_HEADER),
    ] {
        if let Some(value) = input[field].as_str() {
            request
                .headers
                .push((header.to_string(), value.to_string()));
        }
    }
    Ok(request)
}

/// What `pay.redeem` and `pay.account` work with.
pub struct Till<'a, H: HttpPost> {
    pub svc: &'a Service<H>,
    pub plans: &'a Plans,
    pub owed: &'a SharedKey,
    pub now: UnixSecs<WorkerClock>,
}

/// What somebody gives for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    /// A token of an order that is paid.
    Token,
    Voucher,
    /// Nothing: he looks.
    Look,
}

impl<H: HttpPost> Till<'_, H> {
    /// The answer of the payments, and in `paper` the entitlement that the storage does not have yet, for `pay.sign`. So
    /// whoever has just paid does not wait for the timer.
    ///
    /// # Errors
    ///
    /// The answer is too long.
    pub async fn take(&self, gives: Gives, say: &str) -> Result<Value, Wrong> {
        let say: Value = serde_json::from_str(say).unwrap_or(Value::Null);
        let answer = match gives {
            Gives::Token => redeem(self.svc, self.plans, &say, self.now).await,
            Gives::Voucher => voucher(self.svc, self.plans, &say, self.now).await,
            Gives::Look => look(self.svc, &say, self.now).await,
        };
        let answer = answer.unwrap_or_else(|refused| refused);
        let mut out = said(&answer)?;
        let account = say["account"].as_str().map(str::parse::<AccountId>);
        if let (200, Some(Ok(account))) = (answer.status, account) {
            // The month is booked. When this does not work, the timer brings the entitlement.
            let draft = owed_to(self.svc, self.plans, &account, self.now).await;
            if let Some(paper) = draft
                .ok()
                .flatten()
                .and_then(|draft| paper_of(&draft, self.owed))
            {
                out["paper"] = json!(serde_json::to_string(&paper)?);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "calls_test.rs"]
mod tests;
