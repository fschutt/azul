//! `azctl test purchase`: the whole purchase on the running local stack, the way AzDrive and a
//! payer go through it, with the payment sandbox standing in for the providers. A signed price
//! ladder; a card declined then paid in the sandbox's fields; the signed webhook approving the
//! checkout; the sealed signup opened with the claim key; the period tokens issued and one
//! redeemed; a file in and out of the new drive; a renewal at the locked price; a monthly plan's
//! next month; every local method the token server offers (iDEAL, BLIK, TWINT, Pix, Multibanco,
//! ...) paid in the sandbox with its documented test data, each a drive; a Pix through dLocal's
//! and EBANX's stand-ins with the payer's identity asked once and kept nowhere; a returned SEPA
//! debit, a chargeback and a refund, each a reversal on its checkout; the sales and reversals in
//! the tax journal, whose chain verifies.

use std::time::{Duration, Instant};

use azlin_proto::s3req::S3Client;
use serde_json::{json, Value};

use azul_pay_methods::{Flow, Outcome, Registry, TestInput};

use super::dev_helpers::DevView;
use super::{header, send, Suite};
use crate::ctl::dev;

/// How long a webhook may take to change a checkout (the sandbox posts every quarter second).
const WEBHOOK_WAIT: Duration = Duration::from_secs(30);
/// The tier and prepaid months of the purchases.
const TIER: &str = "1TB";
/// The tiers a drive of [`TIER`] moves to: a bigger one (at once) and a smaller one (at the
/// period's end).
const BIGGER: &str = "2TB";
const SMALLER: &str = "500GB";
const MONTHS: i64 = 12;
/// The payer's identity a provider's API wants for a Pix (a test name, a reserved domain, the
/// documented test CPF): passed through once, looked for afterwards.
pub(super) const PAYER_NAME: &str = "Ana Testpagadora";
pub(super) const PAYER_EMAIL: &str = "ana.d37@example.test";
pub(super) const PAYER_DOCUMENT: &str = "53033315550";

pub(super) fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

/// The order `body` with the price that its buyer was shown. An order that names no price is refused with the price now, and here it
/// names that one. An app takes the price from the signed list; these tests are about what comes after the order.
pub(super) async fn with_price(
    http: &reqwest::Client,
    token: &str,
    mut body: Value,
) -> Result<Value, String> {
    let json_of = |r: reqwest::RequestBuilder| async move {
        let answer = r.timeout(Duration::from_secs(20)).send().await;
        let answer = answer.map_err(|e| e.to_string())?;
        answer.json::<Value>().await.map_err(|e| e.to_string())
    };
    let refused = json_of(http.post(format!("{token}/v1/checkout")).json(&body)).await?;
    expect(
        refused["error"] == "price_changed",
        format!("an order without a price: {refused}"),
    )?;
    let price = refused["now"].clone();
    body["shown"] = if body["renews"].is_null() {
        let tiers = json_of(http.get(format!("{token}/v1/tiers"))).await?;
        json!({"of": "list", "list": tiers["ladder"]["version"], "price": price})
    } else {
        json!({"of": "at_most", "price": price})
    };
    Ok(body)
}

/// The running stack: the token server, the payment sandbox, an HTTP client that does not
/// follow redirects (the pages' 303s are what is checked).
pub(super) struct Stack {
    pub(super) http: reqwest::Client,
    pub(super) token: String,
    pub(super) sandbox: String,
}

/// One purchase: its checkout, its claim secret, what the token server answered.
#[derive(Clone)]
pub(super) struct Purchase {
    pub(super) id: String,
    pub(super) secret: azlin_proto::Secret<[u8; 32]>,
    pub(super) answer: Value,
}

impl Stack {
    /// `r`'s status and JSON body, the answer given up after 20 s.
    pub(super) async fn json(&self, r: reqwest::RequestBuilder) -> Result<(u16, Value), String> {
        self.json_within(r, Duration::from_secs(20)).await
    }

    /// `r`'s status and JSON body, the answer given up after `limit`. A check that waits on
    /// the token server's own timeout needs a longer one than [`Stack::json`]'s: reqwest takes
    /// the last timeout set on a request, so one set before `json` would be overwritten.
    pub(super) async fn json_within(
        &self,
        r: reqwest::RequestBuilder,
        limit: Duration,
    ) -> Result<(u16, Value), String> {
        let r = r.timeout(limit).send().await.map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let body = r.bytes().await.map_err(|e| e.to_string())?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    pub(super) async fn post(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        self.json(self.http.post(format!("{}{path}", self.token)).json(&body))
            .await
    }

    pub(super) async fn get(&self, path: &str) -> Result<(u16, Value), String> {
        self.json(self.http.get(format!("{}{path}", self.token)))
            .await
    }

    /// A call to the sandbox (its pages' scripts and its dev switches).
    pub(super) async fn sandbox(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        self.json(
            self.http
                .post(format!("{}{path}", self.sandbox))
                .json(&body),
        )
        .await
    }

    /// The sandbox's Stripe-shaped API with its test key, a form body.
    pub(super) async fn stripe_api(
        &self,
        method: reqwest::Method,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<(u16, Value), String> {
        let (_, keys) = self
            .json(self.http.get(format!("{}/_dev/keys", self.sandbox)))
            .await?;
        let key = keys["providers"]["fake-stripe"]["secret_key"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let body = azlin_token::providers::form_encode(form);
        let r = self
            .http
            .request(method, format!("{}/stripe{path}", self.sandbox))
            .bearer_auth(key)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body);
        self.json(r).await
    }

    /// A payer's form on a sandbox page: `(status, Location or body)`.
    pub(super) async fn submit(
        &self,
        url: &str,
        fields: &[(&str, &str)],
    ) -> Result<(u16, String), String> {
        let body = azlin_token::providers::form_encode(fields);
        let r = self
            .http
            .post(url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let location = r
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let text = r.text().await.map_err(|e| e.to_string())?;
        Ok((status, location.unwrap_or(text)))
    }

    /// A dev switch of the sandbox.
    pub(super) async fn switch(&self, name: &str) -> Result<(), String> {
        let (status, v) = self
            .sandbox("/_dev/switch", json!({ "name": name }))
            .await?;
        expect(status == 200, format!("switch {name}: {status} {v}"))
    }

    /// A checkout through `provider` / `method` on `surface`, with `extra` fields.
    pub(super) async fn checkout(
        &self,
        provider: &str,
        method: &str,
        surface: &str,
        extra: Value,
    ) -> Result<Purchase, String> {
        let (secret, public) = azlin_proto::claim::generate();
        let mut body = json!({"tier": TIER, "months": MONTHS, "provider": provider, "method": method,
                              "surface": surface, "claim_key": azlin_proto::b64(&public),
                              "withdrawal_consent": true, "vat_country": "DE", "country": "DE"});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                b.insert(k.clone(), v.clone());
            }
        }
        let body = with_price(&self.http, &self.token, body).await?;
        let (status, answer) = self.post("/v1/checkout", body).await?;
        expect(status == 201, format!("checkout {status}: {answer}"))?;
        let id = answer["checkout_id"].as_str().unwrap_or("").to_string();
        expect(id.starts_with("ck_"), format!("no checkout id: {answer}"))?;
        Ok(Purchase {
            id,
            secret: secret.into(),
            answer,
        })
    }

    /// The checkout's poll answer once `done` holds, within [`WEBHOOK_WAIT`].
    pub(super) async fn poll(
        &self,
        id: &str,
        done: impl Fn(&Value) -> bool,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + WEBHOOK_WAIT;
        loop {
            let (status, v) = self.get(&format!("/v1/checkout/{id}")).await?;
            if status == 200 && done(&v) {
                return Ok(v);
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "checkout {id} after {} s: {status} {v}",
                    WEBHOOK_WAIT.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// A sandbox page's HTML.
    pub(super) async fn page(&self, url: &str) -> Result<String, String> {
        let r = self
            .http
            .get(url)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        r.text().await.map_err(|e| e.to_string())
    }

    /// Pays a local method's sandbox page with `input`, its documented success, the way its flow
    /// is paid: the test bank's Authorize, the code and the fake phone's approval, the phone
    /// number, the documented email (the sandbox's timeline then pays the voucher or the code).
    async fn pay_local_page(
        &self,
        p: &Purchase,
        flow: Flow,
        input: &TestInput,
    ) -> Result<(), String> {
        let url = p.answer["surface"]["url"]
            .as_str()
            .ok_or_else(|| format!("no page: {}", p.answer))?;
        let value = input.value.as_str();
        match (input.field.as_str(), flow) {
            ("action", Flow::Redirect) => {
                let (status, back) = self
                    .submit(url, &[("bank", "a"), ("action", value)])
                    .await?;
                expect(
                    status == 303,
                    format!("the test bank answered {status}: {back}"),
                )
            }
            ("action", _) => {
                let phone = self.phone_of(&self.page(url).await?)?;
                let (status, page) = self.submit(&phone, &[("action", value)]).await?;
                expect(
                    status == 200,
                    format!("the fake phone answered {status}: {page}"),
                )
            }
            ("code", _) => {
                let (status, phone) = self.submit(url, &[("code", value)]).await?;
                expect(
                    status == 303,
                    format!("the code answered {status}: {phone}"),
                )?;
                let (status, page) = self.submit(&phone, &[("action", "authorize")]).await?;
                expect(
                    status == 200,
                    format!("the fake phone answered {status}: {page}"),
                )
            }
            (field, _) => {
                let (status, page) = self.submit(url, &[(field, value)]).await?;
                expect(
                    status == 200 || status == 303,
                    format!("the page answered {status}: {page}"),
                )
            }
        }
    }

    /// The fake phone a page leads to (a QR's loopback URL, or the approval link).
    fn phone_of(&self, html: &str) -> Result<String, String> {
        self.phone_at(html, "/stripe/phone/")
    }

    /// The fake phone under `prefix` (`/dlocal/phone/`) a page leads to.
    pub(super) fn phone_at(&self, html: &str, prefix: &str) -> Result<String, String> {
        let at = html.find(prefix).ok_or("no fake phone on the page")?;
        let rest = html.get(at..).unwrap_or("");
        let end = rest.find(['"', '<', ' ']).unwrap_or(rest.len());
        Ok(format!("{}{}", self.sandbox, rest.get(..end).unwrap_or("")))
    }

    /// Pays a hosted Stripe-shaped page with a test card: the redirect back.
    async fn pay_card_page(&self, p: &Purchase, card: &str) -> Result<String, String> {
        let url = p.answer["surface"]["url"]
            .as_str()
            .ok_or_else(|| format!("no page: {}", p.answer))?;
        let (status, back) = self
            .submit(
                url,
                &[
                    ("card_number", card),
                    ("exp", "12 / 34"),
                    ("cvc", "123"),
                    ("country", "DE"),
                ],
            )
            .await?;
        expect(
            status == 303,
            format!("the card page answered {status}: {back}"),
        )?;
        Ok(back)
    }
}

impl Stack {
    /// The PaymentIntent the sandbox's Stripe made for `p`'s hosted page
    /// (`.../stripe/c/pay/{session}`), once it was paid.
    pub(super) async fn payment_intent_of(&self, p: &Purchase) -> Result<String, String> {
        let url = p.answer["surface"]["url"]
            .as_str()
            .ok_or_else(|| format!("no page: {}", p.answer))?;
        let session = url
            .split('?')
            .next()
            .and_then(|u| u.rsplit('/').next())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("no session in {url}"))?;
        let path = format!("/v1/checkout/sessions/{session}");
        let (status, cs) = self.stripe_api(reqwest::Method::GET, &path, &[]).await?;
        cs["payment_intent"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("session {status}: {cs}"))
    }

    /// The reference (`pr_...`) the token server gave `p`'s Stripe session: what every event of
    /// its payment names.
    pub(super) async fn reference_of(&self, p: &Purchase) -> Result<String, String> {
        let url = p.answer["surface"]["url"]
            .as_str()
            .ok_or_else(|| format!("no page: {}", p.answer))?;
        let session = url
            .split('?')
            .next()
            .and_then(|u| u.rsplit('/').next())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("no session in {url}"))?;
        let path = format!("/v1/checkout/sessions/{session}");
        let (status, cs) = self.stripe_api(reqwest::Method::GET, &path, &[]).await?;
        cs["client_reference_id"]
            .as_str()
            .or_else(|| cs["metadata"]["provider_ref"].as_str())
            .map(String::from)
            .ok_or_else(|| format!("session {status}: {cs}"))
    }

    /// What the sandbox's Stripe charged for `p`'s hosted page: its PaymentIntent's amount
    /// received and currency (lower case).
    pub(super) async fn charged(&self, p: &Purchase) -> Result<(i64, String), String> {
        let pi = self.payment_intent_of(p).await?;
        let path = format!("/v1/payment_intents/{pi}");
        let (status, intent) = self.stripe_api(reqwest::Method::GET, &path, &[]).await?;
        let amount = intent["amount_received"]
            .as_i64()
            .or_else(|| intent["amount"].as_i64())
            .ok_or_else(|| format!("payment intent {status}: {intent}"))?;
        let currency = intent["currency"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        Ok((amount, currency))
    }

    /// What `provider` itself says it charged for the local payment behind `url` (its page),
    /// read from its API with the sandbox's test keys - dLocal's signed `GET /payments/{id}`,
    /// EBANX's `ws/query` - not from the token server's answer: the amount in the currency's
    /// minor unit, the currency, and whether it was paid.
    pub(super) async fn local_charged(
        &self,
        provider: &str,
        url: &str,
    ) -> Result<(i64, String, bool), String> {
        let (_, keys) = self
            .json(self.http.get(format!("{}/_dev/keys", self.sandbox)))
            .await?;
        let k = &keys["providers"][provider];
        let api = k["api"]
            .as_str()
            .ok_or_else(|| format!("{provider} has no API in the sandbox's keys: {keys}"))?;
        let key = |name: &str| k[name].as_str().unwrap_or("").to_string();
        let id_after = |marker: &str, ends: &[char]| {
            url.split(marker)
                .nth(1)
                .and_then(|rest| rest.split(ends).next())
                .filter(|id| !id.is_empty())
                .map(String::from)
                .ok_or_else(|| format!("no {provider} payment in {url}"))
        };
        let (status, v, payment) = match provider {
            "fake-dlocal" => {
                let id = id_after("/pay/", &['?', '/', '#'][..])?;
                let date = azlin_proto::time::rfc3339_millis(azinit::util::now());
                let login = key("login");
                let sig = azlin_token::providers::dlocal::signature(
                    &key("secret_key"),
                    &login,
                    &date,
                    b"",
                );
                let r = self
                    .http
                    .get(format!("{api}/payments/{id}"))
                    .header("X-Date", &date)
                    .header("X-Login", &login)
                    .header("X-Trans-Key", key("trans_key"))
                    .header("X-Version", "2.1")
                    .header("Authorization", format!("V2-HMAC-SHA256, Signature: {sig}"));
                let (status, v) = self.json(r).await?;
                let paid = v["status"] == "PAID";
                let payment = (v["amount"].clone(), v["currency"].clone(), paid);
                (status, v, payment)
            }
            "fake-ebanx" => {
                let hash = id_after("hash=", &['&', '#'][..])?;
                let body = json!({"integration_key": key("secret_key"), "hash": hash});
                let r = self.http.post(format!("{api}/ws/query")).json(&body);
                let (status, v) = self.json(r).await?;
                let p = &v["payment"];
                let payment = (
                    p["amount_ext"].clone(),
                    p["currency_ext"].clone(),
                    p["status"] == "CO",
                );
                (status, v, payment)
            }
            other => return Err(format!("no API here to read what {other} charged")),
        };
        let (amount, currency, paid) = payment;
        let currency = currency.as_str().unwrap_or("").to_ascii_uppercase();
        let text = match &amount {
            Value::String(t) => t.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let minor = azul_pay_methods::currency::parse_decimal(&text, &currency)
            .ok_or_else(|| format!("{provider}'s payment {status}: {v}"))?;
        Ok((minor, currency, paid))
    }

    /// The sandbox's `/_dev/state`: its webhooks' log, its switches.
    pub(super) async fn sandbox_state(&self) -> Result<Value, String> {
        let (status, state) = self
            .json(self.http.get(format!("{}/_dev/state", self.sandbox)))
            .await?;
        expect(
            status == 200,
            format!("the sandbox's state: {status} {state}"),
        )?;
        Ok(state)
    }
}

/// The drive's own answer (`GET /v1/drives/{id}` with its token).
async fn drive_info(s: &Stack, drive: &str, token: &str) -> Result<Value, String> {
    let url = format!("{}/v1/drives/{drive}", s.token);
    let (status, info) = s.json(s.http.get(url).bearer_auth(token)).await?;
    expect(status == 200, format!("drive {drive}: {status} {info}"))?;
    Ok(info)
}

/// A drive answer's `period_until`, in seconds.
fn period_of(info: &Value) -> Result<i64, String> {
    info["period_until"]
        .as_str()
        .and_then(azlin_proto::time::parse_iso)
        .ok_or_else(|| format!("no period: {info}"))
}

/// A journal entry of `checkout` of `kind` (`sale`, `reversal`), the first.
fn entry_of(entries: &[Value], checkout: &str, kind: &str) -> Result<Value, String> {
    entries
        .iter()
        .find(|e| e["checkout_id"] == checkout && e["kind"] == kind)
        .cloned()
        .ok_or_else(|| format!("no {kind} of {checkout} in the journal"))
}

/// An entry's cents in `column` (`gross_cents`, `vat_cents`).
fn cents(e: &Value, column: &str) -> i64 {
    e[column].as_i64().unwrap_or(0)
}

/// `azctl --env dev --json --yes <args>`: its document, or why it failed (an exit other than 0,
/// a finding included).
pub(super) fn azctl(args: &[&str]) -> Result<Value, String> {
    azctl_run(args, false)
}

/// `azctl --env dev --json --yes <args>`: its document, also when it exits 1 with a finding (a
/// document without a top-level `error`, iso/docs/AZCTL-JSON.md). For a check that reads the
/// figures of a command whose findings are about something else: the UStVA of the running month
/// is never ready to file, and its dry run says so.
pub(super) fn azctl_doc(args: &[&str]) -> Result<Value, String> {
    azctl_run(args, true)
}

fn azctl_run(args: &[&str], findings_ok: bool) -> Result<Value, String> {
    let out = crate::ctx::self_command()
        .args(["--env", dev::DEV_ENV, "--json", "--yes"])
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    // some documents carry `"error": null` when they hold none
    let finding =
        out.status.code() == Some(1) && v.is_object() && v.get("error").is_none_or(Value::is_null);
    if out.status.success() || (findings_ok && finding) {
        Ok(v)
    } else {
        Err(format!(
            "azctl {}: {}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// The signup sealed to `p`'s claim key, opened.
pub(super) fn signup(p: &Purchase, poll: &Value) -> Result<Value, String> {
    let sealed = poll["sealed_signup"]
        .as_str()
        .ok_or_else(|| format!("no sealed_signup: {poll}"))?;
    let plain =
        azlin_proto::claim::open(p.secret.expose(), &p.id, sealed).map_err(|e| e.to_string())?;
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

/// `n` period tokens of `checkout` issued with its issue key (a prepay's months come one a
/// month: at its approval only the first is due), the first redeemed on `drive`: the drive's
/// `period_until`.
async fn tokens(
    s: &Stack,
    checkout: &str,
    issue_key: &str,
    n: usize,
    drive: Option<(&str, &str)>,
) -> Result<String, String> {
    let r = tokens_of(s, TIER, checkout, issue_key, n, drive, false).await?;
    Ok(r.get("period_until")
        .map_or_else(|| format!("{n} issued"), Value::to_string))
}

/// [`tokens`] of `tier`, the first redeemed on `drive` - as a change of its tier with `change`:
/// the redemption's answer (`{}` without a drive).
async fn tokens_of(
    s: &Stack,
    tier: &str,
    checkout: &str,
    issue_key: &str,
    n: usize,
    drive: Option<(&str, &str)>,
    change: bool,
) -> Result<Value, String> {
    let (_, keys) = s.get("/v1/tokens/keys").await?;
    let k = keys["keys"]
        .as_array()
        .and_then(|a| a.iter().find(|k| k["tier"] == tier))
        .cloned()
        .ok_or_else(|| format!("no {tier} issuer key: {keys}"))?;
    let pem = k["public_key_pem"].as_str().unwrap_or("").to_string();
    let year = k["year"].as_i64().unwrap_or(0);
    let key_id = k["key_id"].as_str().unwrap_or("").to_string();
    let mut client = Vec::new();
    let mut blinded = Vec::new();
    for _ in 0..n {
        let (c, b) = azlin_token::blind::client_blind(&pem, tier, year)?;
        client.push(c);
        blinded.push(b);
    }
    let body = json!({"checkout_id": checkout, "issue_key": issue_key, "key_id": key_id, "blinded": blinded});
    let (status, issued) = s.post("/v1/tokens/issue", body).await?;
    expect(status == 200, format!("issue {status}: {issued}"))?;
    let sigs: Vec<String> = issued["blind_signatures"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .ok_or_else(|| format!("no blind_signatures: {issued}"))?;
    expect(sigs.len() == n, format!("{} of {n} signatures", sigs.len()))?;
    let Some((drive, token)) = drive else {
        return Ok(json!({}));
    };
    let (Some(first), Some(sig)) = (client.first(), sigs.first()) else {
        return Err("no token to redeem".into());
    };
    let (signature, randomizer) =
        azlin_token::blind::client_finalize(&pem, tier, year, first, sig)?;
    let mut body = json!({"tier": tier, "year": year, "nonce": first.nonce_hex, "signature": signature, "randomizer": randomizer});
    if change {
        body["change_tier"] = json!(true);
        body["stored_bytes"] = json!(1);
    }
    let r = s
        .json(
            s.http
                .post(format!("{}/v1/drives/{drive}/redeem", s.token))
                .bearer_auth(token)
                .json(&body),
        )
        .await?;
    if change && r.0 == 409 {
        return Ok(r.1);
    }
    expect(r.0 == 200, format!("redeem {}: {}", r.0, r.1))?;
    Ok(r.1)
}

/// One period token of [`TIER`] asked for checkout `checkout` with its `issue_key`: the token
/// server's status and answer (a refusal is no error here).
pub(super) async fn issue_one(
    s: &Stack,
    checkout: &str,
    issue_key: &str,
) -> Result<(u16, Value), String> {
    let (_, keys) = s.get("/v1/tokens/keys").await?;
    let k = keys["keys"]
        .as_array()
        .and_then(|a| a.iter().find(|k| k["tier"] == TIER))
        .cloned()
        .ok_or_else(|| format!("no {TIER} issuer key: {keys}"))?;
    let pem = k["public_key_pem"].as_str().unwrap_or("").to_string();
    let year = k["year"].as_i64().unwrap_or(0);
    let (_, blinded) = azlin_token::blind::client_blind(&pem, TIER, year)?;
    let body = json!({"checkout_id": checkout, "issue_key": issue_key,
                      "key_id": k["key_id"], "blinded": [blinded]});
    s.post("/v1/tokens/issue", body).await
}

/// The S3 client of a signup's drive.
fn drive_client(signup: &Value) -> S3Client {
    let c = &signup["credentials"];
    let creds = azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    };
    S3Client::new(
        signup["drive"]["location"]["endpoint"]
            .as_str()
            .unwrap_or(""),
        signup["drive"]["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

/// The token server's tick (a dev route): the tax journal posted, the price view read anew.
pub(super) async fn tick(s: &Stack) -> Result<(), String> {
    let (status, v) = s.post("/v1/dev/tick", json!({})).await?;
    expect(status == 200, format!("tick {status}: {v}"))
}

/// The first surface the options offer `method` on through `provider`, if they offer it.
fn offered_surface(options: &Value, provider: &str, method: &str) -> Option<String> {
    let offer = options["offers"]
        .as_array()?
        .iter()
        .find(|o| o["provider"] == provider)?;
    let m = offer["methods"]
        .as_array()?
        .iter()
        .find(|m| m["method"] == method)?;
    m["surfaces"]
        .as_array()?
        .first()?
        .as_str()
        .map(String::from)
}

/// What the active signed ladder sells `tier` for, a year at once in `currency`, as `GET
/// /v1/tiers` publishes it.
async fn ladder_year(s: &Stack, tier: &str, currency: &str) -> Result<i64, String> {
    ladder_price(s, tier, currency, "year_cents").await
}

/// The active signed ladder's `field` (`month_cents`, `year_cents`) of `tier` in `currency`, as
/// `GET /v1/tiers` publishes it.
async fn ladder_price(s: &Stack, tier: &str, currency: &str, field: &str) -> Result<i64, String> {
    let (status, tiers) = s.get("/v1/tiers").await?;
    let t = tiers["tiers"]
        .as_array()
        .and_then(|a| a.iter().find(|t| t["id"] == tier))
        .ok_or_else(|| format!("{tier} is not on sale: {status} {tiers}"))?;
    t["prices"][currency][field]
        .as_i64()
        .ok_or_else(|| format!("{tier} has no {currency} {field}: {t}"))
}

/// A ladder for new customers at which [`TIER`] costs a year more than the active one: the
/// active ladder with every price of the tier raised by EUR 10 a year (EUR 1 a month), applied
/// and read by the token server. The new year's price, and the ladder it replaced - to sell
/// again after ([`sell_ladder`]). Raised from the active ladder, not the decided draft: a second
/// run on the same stack read the first run's raised price as `before` and failed (TESTREVIEW27
/// purchase.rs:647).
async fn dearer_ladder(s: &Stack) -> Result<(i64, Value), String> {
    let before = ladder_year(s, TIER, "EUR").await?;
    let shown = azctl(&["prices", "show"])?;
    let replaced = shown["active"].clone();
    expect(replaced.is_object(), format!("no active ladder: {shown}"))?;
    let mut ladder = replaced.clone();
    let tier = ladder["tiers"]
        .as_array_mut()
        .and_then(|a| a.iter_mut().find(|t| t["id"] == TIER))
        .ok_or_else(|| format!("no {TIER} in the active ladder: {replaced}"))?;
    if let Some(prices) = tier["prices"].as_object_mut() {
        for p in prices.values_mut() {
            for (field, more) in [("month_cents", 100), ("year_cents", 1000)] {
                if let Some(c) = p[field].as_i64().filter(|c| *c > 0) {
                    p[field] = json!(c + more);
                }
            }
        }
    }
    sell_ladder(s, "dearer", &ladder).await?;
    let after = ladder_year(s, TIER, "EUR").await?;
    expect(
        after == before + 1000,
        format!("the dearer ladder sells {TIER} at {after}, before {before}"),
    )?;
    Ok((after, replaced))
}

/// `ladder` stored as the price draft `name`, applied for new customers and read by the token
/// server.
async fn sell_ladder(s: &Stack, name: &str, ladder: &Value) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("azlin-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{name}.json"));
    std::fs::write(&file, ladder.to_string()).map_err(|e| e.to_string())?;
    let path = file.display().to_string();
    azctl(&["prices", "draft", "set", name, "--file", &path])?;
    azctl(&["prices", "apply", name])?;
    tick(s).await
}

/// The outcomes, in order, of the token server's deliveries of event type `kind` that named the
/// checkout reference `reference` (a development server's journal, `GET /v1/dev/webhooks`).
async fn deliveries(s: &Stack, reference: &str, kind: &str) -> Result<Vec<String>, String> {
    let (status, v) = s.get("/v1/dev/webhooks").await?;
    expect(
        status == 200,
        format!("the token server's journal: {status} {v}"),
    )?;
    v["journal"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|e| e["reference"] == reference && e["type"] == kind)
                .filter_map(|e| e["outcome"].as_str().map(String::from))
                .collect()
        })
        .ok_or_else(|| format!("the token server's journal holds no list: {v}"))
}

/// The payment events of `checkout` of `kind` in `payments list --all`.
/// A list without its `events` is an error: it was no event, and a check for "none" passed.
fn events(list: &Value, checkout: &str, kind: &str) -> Result<Vec<Value>, String> {
    list["events"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|e| e["checkout_id"] == checkout && e["kind"] == kind)
                .cloned()
                .collect()
        })
        .ok_or_else(|| format!("no events in `payments list --all`: {list}"))
}

impl Stack {
    /// The running stack's token server (`AZLIN_TOKEN_URL`, else the environment's) and payment
    /// sandbox (`AZLIN_PAY_SANDBOX`, else the environment's).
    pub(super) fn of(view: &DevView) -> Result<Stack, String> {
        let sandbox = crate::ctx::var("AZLIN_PAY_SANDBOX")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| view.dev.pay_sandbox.clone())
            .unwrap_or_else(dev::sandbox_url);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| e.to_string())?;
        let token = crate::ctx::var("AZLIN_TOKEN_URL")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| view.dev.token_url.clone());
        Ok(Stack {
            http,
            token,
            sandbox,
        })
    }
}

/// The purchase suite; `quick`: the first purchase only (a ladder, a card, the webhook, the period
/// tokens, a file on the new drive).
pub async fn run(view: &DevView, quick: bool) -> Suite {
    let mut s = Suite::new("purchase");
    let stack = match Stack::of(view) {
        Ok(st) => st,
        Err(e) => {
            s.run_text("an HTTP client", || async move { Err(e) }).await;
            return s;
        }
    };
    let st = &stack;

    s.run_text(
        "the payment sandbox runs and the token server offers its stand-ins",
        || async {
            let r = st
                .json(st.http.get(format!("{}/health", st.sandbox)))
                .await?;
            expect(
                r.0 == 200 && r.1["test_only"] == true,
                format!("sandbox {}: {}", r.0, r.1),
            )?;
            let (status, o) = st
                .get(&format!(
                    "/v1/checkout/options?tier={TIER}&months={MONTHS}&country=DE&currency=EUR"
                ))
                .await?;
            expect(status == 200, format!("options {status}: {o}"))?;
            let ids: Vec<&str> = o["offers"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x["provider"].as_str()).collect())
                .ok_or_else(|| format!("no offers: {o}"))?;
            expect(
                ids.contains(&"fake-stripe") && ids.contains(&"fake-gocardless"),
                format!("offers {ids:?}"),
            )?;
            Ok(format!(
                "offers {ids:?}, price {}",
                o["price"]["amount_cents"]
            ))
        },
    )
    .await;

    // the operator's signed ladder (`map key init`, `prices draft seed`, `prices apply`), read
    // by the token server at its next tick
    let ladder = std::sync::Mutex::new(0i64);
    s.run_text(
        "a signed price ladder is what new customers buy from",
        || async {
            azctl(&["map", "key", "init"])?;
            azctl(&["prices", "draft", "seed"])?;
            azctl(&["prices", "apply", "decided"])?;
            tick(st).await?;
            let (status, tiers) = st.get("/v1/tiers").await?;
            let version = tiers["ladder"]["version"].as_i64().unwrap_or(0);
            expect(
                status == 200 && version >= 1,
                format!("tiers {status}: {}", tiers["ladder"]),
            )?;
            *ladder.lock().unwrap_or_else(|p| p.into_inner()) = version;
            Ok(format!("ladder version {version}"))
        },
    )
    .await;
    let version = *ladder.lock().unwrap_or_else(|p| p.into_inner());

    // 1. a card in the sandbox's fields (the popover's surface): declined, then paid
    let first: std::sync::Mutex<Option<(Purchase, Value)>> = std::sync::Mutex::new(None);
    s.run_text("a card declined then paid in the sandbox's fields approves the checkout through the signed webhook", || async {
        let p = st.checkout("fake-stripe", "card", "fields", json!({})).await?;
        let surface = &p.answer["surface"];
        expect(surface["kind"] == "fields", format!("surface {surface}"))?;
        expect(p.answer["price_lock"]["version"].as_i64() == Some(version), format!("lock {}", p.answer["price_lock"]))?;
        let secret = surface["client_secret"].as_str().unwrap_or("").to_string();
        let confirm = |card: &str| json!({"client_secret": secret, "card_number": card, "exp": "1234", "cvc": "123", "country": "DE"});
        let (_, declined) = st.sandbox("/stripe/confirm", confirm("4000000000000002")).await?;
        expect(declined["code"] == "card_declined", format!("{declined}"))?;
        let (_, real) = st.sandbox("/stripe/confirm", confirm("4111111111111111")).await?;
        expect(real["code"] == "sandbox_test_cards_only", format!("a real number: {real}"))?;
        let (_, paid) = st.sandbox("/stripe/confirm", confirm("4242424242424242")).await?;
        expect(paid["result"] == "succeeded", format!("{paid}"))?;
        let poll = st.poll(&p.id, |v| v["status"] == "approved" && v["sealed_signup"].is_string()).await?;
        let su = signup(&p, &poll)?;
        expect(su["drive"]["id"].is_string(), format!("no drive in the signup: {su}"))?;
        // what the provider charged is the checkout's amount, in its currency (TESTREVIEW27)
        let pi = secret.split("_secret_").next().unwrap_or("");
        let (_, intent) = st.stripe_api(reqwest::Method::GET, &format!("/v1/payment_intents/{pi}"), &[]).await?;
        let euros = intent["currency"].as_str().is_some_and(|c| c.eq_ignore_ascii_case("eur"));
        expect(
            euros && intent["amount"] == p.answer["amount_cents"],
            format!("the provider charged {} {} for a checkout of {}", intent["amount"], intent["currency"], p.answer["amount_cents"]),
        )?;
        // ... and that amount is the price the signed ladder publishes for the tier's year
        // (TESTREVIEW27 purchase.rs:585, :703), not only what the checkout said
        let year = ladder_year(st, TIER, "EUR").await?;
        expect(
            intent["amount"].as_i64() == Some(year),
            format!("the provider charged {} for {MONTHS} months of {TIER}; the ladder's year is {year}", intent["amount"]),
        )?;
        *first.lock().unwrap_or_else(|x| x.into_inner()) = Some((p.clone(), su));
        Ok(format!("checkout {} approved, amount {}", p.id, p.answer["amount_cents"]))
    })
    .await;
    let first = first.lock().unwrap_or_else(|x| x.into_inner()).clone();

    // TESTREVIEW27 (money): the provider's signed word that a payment of a tenth of the price
    // went through approves nothing - the token server compares what was charged with the
    // checkout's amount
    s.run_text("a payment the provider says was a tenth of the price approves nothing", || async {
        let p = st.checkout("fake-stripe", "card", "fields", json!({})).await?;
        let secret = p.answer["surface"]["client_secret"].as_str().unwrap_or("").to_string();
        let pi = secret.split("_secret_").next().unwrap_or("").to_string();
        let (_, intent) = st.stripe_api(reqwest::Method::GET, &format!("/v1/payment_intents/{pi}"), &[]).await?;
        let reference = intent["metadata"]["provider_ref"]
            .as_str()
            .ok_or_else(|| format!("no reference on the payment: {intent}"))?
            .to_string();
        let amount = p.answer["amount_cents"].as_i64().unwrap_or(0);
        let (_, keys) = st.json(st.http.get(format!("{}/_dev/keys", st.sandbox))).await?;
        let whsec = keys["providers"]["fake-stripe"]["webhook_secret"].as_str().unwrap_or("").to_string();
        let now = azinit::util::now();
        let short = json!({"id": pi, "object": "payment_intent", "status": "succeeded",
                           "amount": amount / 10, "amount_received": amount / 10, "currency": "eur",
                           "metadata": {"provider_ref": reference}});
        let event = json!({"id": format!("evt_short_{}", p.id), "object": "event", "created": now,
                           "type": "payment_intent.succeeded", "data": {"object": short}});
        let body = serde_json::to_vec(&event).map_err(|e| e.to_string())?;
        let sig = azlin_token::providers::stripe::sign(&whsec, now, &body);
        let hook = st
            .http
            .post(format!("{}/v1/webhook/fake-stripe", st.token))
            .header("Stripe-Signature", sig)
            .header("content-type", "application/json")
            .body(body);
        let (status, answer) = st.json(hook).await?;
        // applied (not ignored, not a duplicate): its decline is the event's effect
        expect(status == 200 && answer["applied"] == 1, format!("the webhook: {status} {answer}"))?;
        let (_, poll) = st.get(&format!("/v1/checkout/{}", p.id)).await?;
        expect(poll["status"] == "pending", format!("a tenth of the price approved it: {poll}"))?;
        let list = azctl(&["payments", "list", "--all"])?;
        let declined = events(&list, &p.id, "declined")?;
        expect(
            declined.iter().any(|e| e["reason"].as_str().is_some_and(|r| r.contains("charged"))),
            format!("no decline naming what the provider charged: {declined:?}"),
        )?;
        // the control: the same signed event at the full amount approves it
        let full = json!({"id": pi, "object": "payment_intent", "status": "succeeded",
                          "amount": amount, "amount_received": amount, "currency": "eur",
                          "metadata": {"provider_ref": reference}});
        let event = json!({"id": format!("evt_full_{}", p.id), "object": "event", "created": now,
                           "type": "payment_intent.succeeded", "data": {"object": full}});
        let body = serde_json::to_vec(&event).map_err(|e| e.to_string())?;
        let sig = azlin_token::providers::stripe::sign(&whsec, now, &body);
        let hook = st
            .http
            .post(format!("{}/v1/webhook/fake-stripe", st.token))
            .header("Stripe-Signature", sig)
            .header("content-type", "application/json")
            .body(body);
        let (status, answer) = st.json(hook).await?;
        expect(status == 200 && answer["applied"] == 1, format!("the full payment: {status} {answer}"))?;
        st.poll(&p.id, |v| v["status"] == "approved").await?;
        Ok(format!("checkout {} stayed pending after a payment of {} for {amount}, and the whole amount approved it", p.id, amount / 10))
    })
    .await;

    s.run_text(
        "the paid months' first period token is issued (one a month) and redeemed on the new drive",
        || async {
            let (p, su) = first.clone().ok_or("no paid checkout")?;
            let key = su["period_tokens"]["issue_key"]
                .as_str()
                .ok_or_else(|| format!("{}", su["period_tokens"]))?;
            let drive = su["drive"]["id"].as_str().unwrap_or("");
            let token = su["drive_token"].as_str().unwrap_or("");
            let before = drive_info(st, drive, token).await?;
            let until = tokens(st, &p.id, key, 1, Some((drive, token))).await?;
            // TESTREVIEW27 (purchase.rs:607): the token adds its month to the new drive's period,
            // and the drive is the tier bought with its quota, on the token server and on the node
            let after = drive_info(st, drive, token).await?;
            let added = period_of(&after)? - period_of(&before)?;
            expect(
                added == 30 * 86_400,
                format!(
                    "the token added {added} s: {} then {}",
                    before["period_until"], after["period_until"]
                ),
            )?;
            let quota = azlin_token::tiers::quota_of(TIER)
                .map(|(_, q)| q)
                .ok_or("no quota of the tier")?;
            expect(
                after["tier"] == TIER && after["quota_bytes"].as_i64() == Some(quota),
                format!("the drive is {TIER} of {quota} bytes: {after}"),
            )?;
            let c = drive_client(&su);
            let now = azinit::util::now();
            let head = c.build(now, "HEAD", c.bucket_path(), vec![], vec![], vec![], "");
            let head = send(&st.http, head).await.map_err(|e| e.to_string())?;
            let on_node = header(&head.1, "x-azlin-quota-bytes")
                .unwrap_or("")
                .to_string();
            expect(
                on_node == quota.to_string(),
                format!("the node's quota of the drive: {on_node:?}, not {quota}"),
            )?;
            Ok(format!(
                "1 of {MONTHS} issued, the drive runs until {until}, {quota} bytes"
            ))
        },
    )
    .await;

    s.run_text("the new drive takes a file and gives it back", || async {
        let (_, su) = first.clone().ok_or("no paid checkout")?;
        let c = drive_client(&su);
        let data = b"a file bought through the payment sandbox".to_vec();
        let now = azinit::util::now();
        let r = send(
            &st.http,
            c.put_object(
                now,
                "Documents/bought.txt",
                data.clone(),
                "text/plain",
                vec![],
            ),
        )
        .await
        .map_err(|e| e.to_string())?;
        expect(
            r.0 == 200,
            format!("put {} {}", r.0, String::from_utf8_lossy(&r.2)),
        )?;
        let r = send(
            &st.http,
            c.get_object(now, "Documents/bought.txt", None, vec![]),
        )
        .await
        .map_err(|e| e.to_string())?;
        expect(r.0 == 200 && r.2 == data, format!("get {}", r.0))?;
        Ok("put and get, byte for byte".into())
    })
    .await;
    if quick {
        return s;
    }

    // 2. a renewal keeps the price its checkout locked
    s.run_text(
        "a renewal pays the price its checkout locked and adds months to the same drive",
        || async {
            let (p, su) = first.clone().ok_or("no paid checkout")?;
            let key = su["period_tokens"]["issue_key"]
                .as_str()
                .unwrap_or("")
                .to_string();
            // TESTREVIEW27 (purchase.rs:839): a dearer ladder for new customers first, so a
            // renewal that ignored its lock would pay the new price
            let (dearer, replaced) = dearer_ladder(st).await?;
            let checked = async {
                expect(
                    Some(dearer) != p.answer["amount_cents"].as_i64(),
                    format!("the new ladder's year of {TIER} is still {dearer}"),
                )?;
                let r = st
                    .checkout(
                        "fake-stripe",
                        "card",
                        "page",
                        json!({"renews": {"checkout_id": p.id, "issue_key": key}}),
                    )
                    .await?;
                expect(
                    r.answer["amount_cents"] == p.answer["amount_cents"],
                    format!(
                        "{} after {} (new customers pay {dearer})",
                        r.answer["amount_cents"], p.answer["amount_cents"]
                    ),
                )?;
                expect(
                    r.answer["price_lock"]["renews"] == p.id.as_str(),
                    format!("lock {}", r.answer["price_lock"]),
                )?;
                st.pay_card_page(&r, "4242424242424242").await?;
                let poll = st
                    .poll(&r.id, |v| {
                        v["status"] == "approved" && v["sealed_signup"].is_string()
                    })
                    .await?;
                let renewal = signup(&r, &poll)?;
                expect(
                    renewal["renewal_of"] == p.id.as_str() && renewal["drive"].is_null(),
                    format!("{renewal}"),
                )?;
                let rkey = renewal["period_tokens"]["issue_key"].as_str().unwrap_or("");
                // TESTREVIEW27 (purchase.rs:698): the renewal's month goes to the same drive, and the
                // provider charged the price the first checkout locked
                let drive = su["drive"]["id"].as_str().unwrap_or("");
                let token = su["drive_token"].as_str().unwrap_or("");
                let before = period_of(&drive_info(st, drive, token).await?)?;
                tokens(st, &r.id, rkey, 1, Some((drive, token))).await?;
                let after = period_of(&drive_info(st, drive, token).await?)?;
                expect(
                    after - before == 30 * 86_400,
                    format!("the renewal added {} s to {drive}", after - before),
                )?;
                let (amount, currency) = st.charged(&r).await?;
                expect(
                    Some(amount) == p.answer["amount_cents"].as_i64() && currency == "eur",
                    format!(
                        "the renewal charged {amount} {currency}, the lock says {} (new customers pay {dearer})",
                        p.answer["amount_cents"]
                    ),
                )?;
                Ok::<String, String>(format!(
                    "renewal {} at {}, {drive} a month longer",
                    r.id, r.answer["amount_cents"]
                ))
            }
            .await;
            // the ladder before the dearer one sells again, whatever the checks found: the stack
            // sells at its own prices after this run (TESTREVIEW27 purchase.rs:647)
            let restored = sell_ladder(st, "before-dearer", &replaced).await;
            let done = checked?;
            restored.map_err(|e| format!("the ladder before the dearer one: {e}"))?;
            Ok(done)
        },
    )
    .await;

    // 2b. a tier change (decision 5): period tokens only, redeemed as the drive's new tier
    s.run_text(
        "a bigger tier bought for the drive moves it at once with its remaining days credited",
        || async {
            let (_, su) = first.clone().ok_or("no paid checkout")?;
            let drive = su["drive"]["id"].as_str().unwrap_or("").to_string();
            let token = su["drive_token"].as_str().unwrap_or("").to_string();
            let p = st
                .checkout(
                    "fake-stripe",
                    "card",
                    "page",
                    json!({"tier": BIGGER, "months": 1, "grant": "period_tokens", "upgrade": true}),
                )
                .await?;
            st.pay_card_page(&p, "4242424242424242").await?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            let tok = signup(&p, &poll)?;
            expect(
                tok["grant"] == "period_tokens"
                    && tok["drive"].is_null()
                    && tok["renewal_of"].is_null(),
                format!("{tok}"),
            )?;
            let key = tok["period_tokens"]["issue_key"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let answer =
                tokens_of(st, BIGGER, &p.id, &key, 1, Some((&drive, &token)), true).await?;
            expect(
                answer["tier"] == BIGGER && answer["credited_days"].is_number(),
                format!("{answer}"),
            )?;
            let (_, info) = st
                .json(
                    st.http
                        .get(format!("{}/v1/drives/{drive}", st.token))
                        .bearer_auth(&token),
                )
                .await?;
            expect(info["tier"] == BIGGER, format!("the drive's tier: {info}"))?;
            Ok(format!(
                "{drive} on {BIGGER}, {} days credited",
                answer["credited_days"]
            ))
        },
    )
    .await;

    s.run_text(
        "a smaller tier bought for the drive waits for the end of its paid period",
        || async {
            let (_, su) = first.clone().ok_or("no paid checkout")?;
            let drive = su["drive"]["id"].as_str().unwrap_or("").to_string();
            let token = su["drive_token"].as_str().unwrap_or("").to_string();
            let p = st
                .checkout(
                    "fake-stripe",
                    "card",
                    "page",
                    json!({"tier": SMALLER, "months": 1, "grant": "period_tokens"}),
                )
                .await?;
            st.pay_card_page(&p, "4242424242424242").await?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            let tok = signup(&p, &poll)?;
            let key = tok["period_tokens"]["issue_key"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let answer =
                tokens_of(st, SMALLER, &p.id, &key, 1, Some((&drive, &token)), true).await?;
            expect(
                answer["error"] == "change_not_due" && answer["from"].is_string(),
                format!("{answer}"),
            )?;
            Ok(format!("{SMALLER} from {}", answer["from"]))
        },
    )
    .await;

    // 3. a monthly plan: the free month, then the next month paid when the sandbox advances it
    s.run_text(
        "a monthly plan starts with its free month and the next month's charge adds a month",
        || async {
            let p = st
                .checkout(
                    "fake-stripe",
                    "card",
                    "page",
                    json!({"recurring": true, "months": 1}),
                )
                .await?;
            st.pay_card_page(&p, "4242424242424242").await?;
            let poll = st.poll(&p.id, |v| v["status"] == "approved").await?;
            expect(
                poll["months_paid"] == 1 && poll["recurring"] == true,
                format!("{poll}"),
            )?;
            let (status, v) = st
                .sandbox(
                    "/_dev/advance",
                    json!({"provider": "fake-stripe", "months": 1}),
                )
                .await?;
            expect(
                status == 200 && v["charged"].as_i64().unwrap_or(0) >= 1,
                format!("advance {status}: {v}"),
            )?;
            let poll = st.poll(&p.id, |v| v["months_paid"] == 2).await?;
            // TESTREVIEW27 (purchase.rs:698, the monthly plan): the plan costs the signed
            // ladder's month, and the month the provider charged is booked once at that price
            let month = ladder_price(st, TIER, "EUR", "month_cents").await?;
            expect(
                p.answer["amount_cents"].as_i64() == Some(month),
                format!(
                    "the plan's month is {}, the ladder's {month}",
                    p.answer["amount_cents"]
                ),
            )?;
            tick(st).await?;
            let paid = events(&azctl(&["payments", "list", "--all"])?, &p.id, "paid")?;
            expect(
                paid.len() == 1 && paid[0]["amount_cents"].as_i64() == Some(month),
                format!(
                    "{}: the charged month booked as {paid:?}, the ladder's month {month}",
                    p.id
                ),
            )?;
            Ok(format!(
                "plan {}: {} months, the second at {month}",
                p.id, poll["months_paid"]
            ))
        },
    )
    .await;

    // 4. a SEPA debit through the GoCardless-shaped flow that the bank returns
    let returned = std::sync::Mutex::new(String::new());
    s.run_text(
        "a SEPA debit the bank returns reverses its checkout",
        || async {
            st.switch("return_next_debit").await?;
            let p = st
                .checkout("fake-gocardless", "sepa_debit", "page", json!({}))
                .await?;
            let url = p.answer["surface"]["url"]
                .as_str()
                .ok_or_else(|| format!("{}", p.answer))?
                .to_string();
            let (status, page) = st
                .submit(
                    &url,
                    &[
                        ("holder", "Test Holder"),
                        ("iban", "DE89 3704 0044 0532 0130 00"),
                    ],
                )
                .await?;
            expect(
                status == 200 && page.contains("mandate"),
                format!("details {status}"),
            )?;
            let (status, _) = st.submit(&format!("{url}/mandate"), &[]).await?;
            expect(status == 200, format!("mandate {status}"))?;
            let (status, back) = st
                .submit(&format!("{url}/bank"), &[("decision", "confirm")])
                .await?;
            expect(status == 303, format!("bank {status}: {back}"))?;
            let approved = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            let su = signup(&p, &approved)?;
            let poll = st.poll(&p.id, |v| v["status"] == "reversed").await?;
            // TESTREVIEW27 (purchase.rs:871): the returned debit's payer mints no more months
            let key = su["period_tokens"]["issue_key"].as_str().unwrap_or("");
            let (status, refused) = issue_one(st, &p.id, key).await?;
            expect(
                status == 409 && refused["error"] == "not_paid",
                format!("a returned debit's checkout issued a period token: {status} {refused}"),
            )?;
            *returned.lock().unwrap_or_else(|x| x.into_inner()) = p.id.clone();
            Ok(format!(
                "checkout {} {}; no period token for it",
                p.id, poll["status"]
            ))
        },
    )
    .await;

    // 5. a card payment charged back
    let charged_back = std::sync::Mutex::new(String::new());
    s.run_text(
        "a chargeback reverses the card payment's checkout",
        || async {
            st.switch("chargeback_next").await?;
            let p = st
                .checkout("fake-stripe", "card", "page", json!({}))
                .await?;
            st.pay_card_page(&p, "4242424242424242").await?;
            let approved = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            let su = signup(&p, &approved)?;
            st.poll(&p.id, |v| v["status"] == "reversed").await?;
            // TESTREVIEW27 (money): the reversed checkout's payer mints no more months
            let key = su["period_tokens"]["issue_key"].as_str().unwrap_or("");
            let (status, refused) = issue_one(st, &p.id, key).await?;
            expect(
                status == 409 && refused["error"] == "not_paid",
                format!("a reversed checkout issued a period token: {status} {refused}"),
            )?;
            *charged_back.lock().unwrap_or_else(|x| x.into_inner()) = p.id.clone();
            Ok(format!(
                "checkout {} reversed; no period token for it",
                p.id
            ))
        },
    )
    .await;

    // 5b. TESTREVIEW27 (purchase.rs:153): a webhook the provider delivers twice books once. The
    // sandbox drops its next delivery (the charge's, which moves nothing) and sends the one after
    // it (the PaymentIntent's success, which approves) twice.
    s.run_text(
        "a payment's webhook delivered twice books one sale",
        || async {
            let p = st
                .checkout("fake-stripe", "card", "page", json!({}))
                .await?;
            st.switch("drop_next_webhook").await?;
            st.switch("duplicate_next_webhook").await?;
            st.pay_card_page(&p, "4242424242424242").await?;
            st.poll(&p.id, |v| v["status"] == "approved").await?;
            // TESTREVIEW27 (purchase.rs:1105): this checkout's PaymentIntent success, as the
            // token server took it: once applied, once answered a duplicate by its event id - not
            // left to the approved status to absorb (the sandbox's log names no checkout)
            let reference = st.reference_of(&p).await?;
            let deadline = Instant::now() + WEBHOOK_WAIT;
            let outcomes = loop {
                let outcomes = deliveries(st, &reference, "payment_intent.succeeded").await?;
                if outcomes.len() >= 2 {
                    break outcomes;
                }
                expect(
                    Instant::now() < deadline,
                    format!(
                        "{}: the payment's success was not delivered twice: {outcomes:?}",
                        p.id
                    ),
                )?;
                tokio::time::sleep(Duration::from_millis(500)).await;
            };
            expect(
                outcomes == ["applied", "duplicate"],
                format!(
                    "{}: the PaymentIntent's deliveries became {outcomes:?}",
                    p.id
                ),
            )?;
            tick(st).await?;
            let list = azctl(&["payments", "list", "--all"])?;
            let paid = events(&list, &p.id, "paid")?;
            expect(paid.len() == 1, format!("{}: {paid:?}", p.id))?;
            let journal = azctl(&["finance", "journal"])?;
            let entries = journal["entries"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("no entries in the journal: {journal}"))?;
            let sales = entries
                .iter()
                .filter(|e| e["checkout_id"] == p.id.as_str() && e["kind"] == "sale")
                .count();
            expect(sales == 1, format!("{}: {sales} sales booked", p.id))?;
            Ok(format!(
                "{}: delivered twice, one paid event, one sale",
                p.id
            ))
        },
    )
    .await;

    // 5b'. TESTREVIEW27 (purchase.rs:153, :1105): a payment none of whose webhooks arrive is
    // found by the token server's reconcile, which reads its session at the provider
    s.run_text(
        "a payment whose webhooks are all lost is found by the reconcile",
        || async {
            let p = st
                .checkout("fake-stripe", "card", "page", json!({}))
                .await?;
            let reference = st.reference_of(&p).await?;
            let dropped = |state: &Value| state["webhooks"]["dropped"].as_u64().unwrap_or(0);
            let before = dropped(&st.sandbox_state().await?);
            let (status, v) = st.sandbox("/_dev/drop", json!({ "id": reference })).await?;
            expect(status == 200, format!("drop {status}: {v}"))?;
            let paid = st.pay_card_page(&p, "4242424242424242").await;
            // the payment's success and the session's completion lost, then the switch off
            let deadline = Instant::now() + WEBHOOK_WAIT;
            let lost = loop {
                let state = st.sandbox_state().await?;
                if dropped(&state) >= before + 2 || Instant::now() > deadline {
                    break dropped(&state).saturating_sub(before);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            };
            let reset = st.sandbox("/_dev/reset", json!({})).await;
            paid?;
            reset?;
            expect(
                lost >= 2,
                format!("{}: {lost} webhook(s) lost, not the payment's", p.id),
            )?;
            for kind in ["payment_intent.succeeded", "checkout.session.completed"] {
                let taken = deliveries(st, &reference, kind).await?;
                expect(
                    taken.is_empty(),
                    format!("{}: a lost {kind} arrived: {taken:?}", p.id),
                )?;
            }
            let (status, v) = st.post("/v1/dev/reconcile", json!({})).await?;
            expect(status == 200, format!("the reconcile: {status} {v}"))?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            signup(&p, &poll)?;
            tick(st).await?;
            let paid = events(&azctl(&["payments", "list", "--all"])?, &p.id, "paid")?;
            expect(paid.len() == 1, format!("{}: {paid:?}", p.id))?;
            Ok(format!(
                "{}: {lost} webhooks lost, approved by the reconcile, one paid event",
                p.id
            ))
        },
    )
    .await;

    // 5c. TESTREVIEW27 (purchase.rs:153): the refund's webhook arrives before the payment's (a
    // provider's deliveries are not ordered): the checkout ends reversed, with one sale and one
    // reversal booked that net to nothing, and nothing is handed out
    s.run_text(
        "a refund whose webhook arrives before its payment's ends reversed, with one sale and one reversal",
        || async {
            let p = st
                .checkout("fake-stripe", "card", "page", json!({}))
                .await?;
            let (status, v) = st.sandbox("/_dev/delay", json!({"secs": 20})).await?;
            expect(status == 200, format!("delay {status}: {v}"))?;
            let paid = st.pay_card_page(&p, "4242424242424242").await;
            // the refund's webhooks go out at once, the payment's 20 s later
            let undo = st.sandbox("/_dev/delay", json!({"secs": 0})).await;
            paid?;
            let (status, v) = undo?;
            expect(status == 200, format!("delay {status}: {v}"))?;
            let pi = st.payment_intent_of(&p).await?;
            let (status, refund) = st
                .stripe_api(
                    reqwest::Method::POST,
                    "/v1/refunds",
                    &[("payment_intent", pi.as_str())],
                )
                .await?;
            expect(status == 200, format!("refund {status}: {refund}"))?;
            st.poll(&p.id, |v| v["status"] == "reversed").await?;
            let deadline = Instant::now() + Duration::from_secs(20) + WEBHOOK_WAIT;
            while events(&azctl(&["payments", "list", "--all"])?, &p.id, "paid")?.is_empty() {
                expect(
                    Instant::now() < deadline,
                    format!("{}: the payment's webhook booked no sale", p.id),
                )?;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            // the session's own success after it books nothing more: waited for as the token
            // server took it, not slept for (TESTREVIEW27 purchase.rs:1201)
            let reference = st.reference_of(&p).await?;
            let deadline = Instant::now() + Duration::from_secs(20) + WEBHOOK_WAIT;
            while deliveries(st, &reference, "checkout.session.completed").await?.is_empty() {
                expect(
                    Instant::now() < deadline,
                    format!("{}: the session's own success never arrived", p.id),
                )?;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            tick(st).await?;
            let (_, poll) = st.get(&format!("/v1/checkout/{}", p.id)).await?;
            expect(
                poll["status"] == "reversed" && poll["sealed_signup"].is_null(),
                format!("reversed, nothing handed out: {poll}"),
            )?;
            let list = azctl(&["payments", "list", "--all"])?;
            let (sold, back) = (
                events(&list, &p.id, "paid")?.len(),
                events(&list, &p.id, "refund")?.len(),
            );
            expect(
                (sold, back) == (1, 1),
                format!("{}: {sold} paid, {back} refund events", p.id),
            )?;
            let journal = azctl(&["finance", "journal"])?;
            let entries = journal["entries"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("no entries in the journal: {journal}"))?;
            let mine: Vec<&Value> = entries
                .iter()
                .filter(|e| e["checkout_id"] == p.id.as_str())
                .collect();
            let count = |kind: &str| mine.iter().filter(|e| e["kind"] == kind).count();
            let net: i64 = mine.iter().map(|e| cents(e, "gross_cents")).sum();
            expect(
                count("sale") == 1 && count("reversal") == 1 && net == 0,
                format!("{}: the books {mine:?}", p.id),
            )?;
            Ok(format!("{}: reversed, a sale and its reversal booked", p.id))
        },
    )
    .await;

    // 6. a refund made at the provider (its dashboard: here the sandbox's API with its key)
    s.run_text(
        "a refund made at the provider is recorded on its checkout",
        || async {
            let (p, _) = first.clone().ok_or("no paid checkout")?;
            let secret = p.answer["surface"]["client_secret"].as_str().unwrap_or("");
            let session = secret.split("_secret_").next().unwrap_or("");
            let (status, cs) = st
                .stripe_api(
                    reqwest::Method::GET,
                    &format!("/v1/checkout/sessions/{session}"),
                    &[],
                )
                .await?;
            let pi = cs["payment_intent"]
                .as_str()
                .ok_or_else(|| format!("session {status}: {cs}"))?
                .to_string();
            let (status, refund) = st
                .stripe_api(
                    reqwest::Method::POST,
                    "/v1/refunds",
                    &[("payment_intent", pi.as_str()), ("amount", "1000")],
                )
                .await?;
            expect(status == 200, format!("refund {status}: {refund}"))?;
            // a refund of a part (EUR 10 of 59.99) is booked and leaves the checkout paid
            let deadline = Instant::now() + WEBHOOK_WAIT;
            while events(&azctl(&["payments", "list", "--all"])?, &p.id, "refund")?.is_empty() {
                expect(
                    Instant::now() < deadline,
                    format!(
                        "no refund event on {} after {} s",
                        p.id,
                        WEBHOOK_WAIT.as_secs()
                    ),
                )?;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let (_, poll) = st.get(&format!("/v1/checkout/{}", p.id)).await?;
            expect(
                poll["status"] == "approved",
                format!("a part refunded, still paid: {}", poll["status"]),
            )?;
            Ok(format!("refund {} on {}", refund["id"], p.id))
        },
    )
    .await;

    // 6b. every local method the token server offers, each paid in the sandbox the way its
    // flow is paid (with its documented test data, as the registry has it), each a drive
    s.run_text(
        "every local method the token server offers is paid in the sandbox and its drive appears",
        || async {
            let registry = Registry::builtin().map_err(|e| e.to_string())?;
            let (mut paid, mut elsewhere) = (Vec::new(), Vec::new());
            // a route without a registry method or a success input was passed over unlisted
            // (TESTREVIEW27 every_offered_local_method_is_paid): each is named now
            let mut untested = Vec::new();
            for route in registry
                .routes
                .iter()
                .filter(|r| r.provider == "stripe" && r.faked())
            {
                // the card, SEPA and PayPal steps above pay those
                if ["card", "sepa_debit", "paypal"].contains(&route.provider_type.as_str()) {
                    continue;
                }
                let Some(method) = registry.method(&route.method) else {
                    untested.push(format!("{}: no registry method", route.method));
                    continue;
                };
                let success = route
                    .test_inputs
                    .iter()
                    .filter(|t| t.outcome == Outcome::Succeeded)
                    .min_by_key(|t| t.after_minutes);
                let Some(success) = success else {
                    untested.push(format!("{}: no input that pays", route.method));
                    continue;
                };
                let mut done = false;
                for country in method.countries.iter().filter(|c| *c != "*") {
                    let (status, o) = st
                        .get(&format!(
                            "/v1/checkout/options?tier={TIER}&months={MONTHS}&country={country}"
                        ))
                        .await?;
                    let surface = if status == 200 {
                        offered_surface(&o, "fake-stripe", &route.method)
                    } else {
                        None
                    };
                    let Some(surface) = surface else { continue };
                    let extra = json!({"vat_country": country, "country": country});
                    let p = match st
                        .checkout("fake-stripe", &route.method, &surface, extra)
                        .await
                    {
                        Ok(p) => p,
                        // the operator's sales policy, not the payment method: try the next country
                        Err(e) if e.contains("blocked_country") => continue,
                        Err(e) => return Err(format!("{} in {country}: {e}", route.method)),
                    };
                    st.pay_local_page(&p, method.flow, success)
                        .await
                        .map_err(|e| format!("{} in {country}: {e}", route.method))?;
                    let poll = st
                        .poll(&p.id, |v| {
                            v["status"] == "approved" && v["sealed_signup"].is_string()
                        })
                        .await?;
                    let su = signup(&p, &poll)?;
                    expect(
                        su["drive"]["id"].is_string(),
                        format!("{}: no drive in the signup", route.method),
                    )?;
                    paid.push(format!("{} ({country})", route.method));
                    done = true;
                    break;
                }
                if !done {
                    elsewhere.push(route.method.clone());
                }
            }
            expect(
                !paid.is_empty(),
                format!("no local method was offered; not offered or not sold here: {elsewhere:?}"),
            )?;
            expect(
                untested.is_empty(),
                format!("faked routes the sandbox cannot pay: {untested:?}"),
            )?;
            Ok(format!(
                "paid: {}; not offered to a German business or not sold here: {}",
                paid.join(", "),
                elsewhere.join(", ")
            ))
        },
    )
    .await;

    // 6c. a Pix through the stand-ins whose APIs want the payer's identity: the options say which
    // fields, the checkout carries exactly those once, the drive appears, and neither the sandbox
    // nor the checkout's answers name the payer
    s.run_text("a Pix through dLocal's and EBANX's stand-ins asks the payer once, keeps nothing and its drive appears", || async {
        let (status, o) = st.get(&format!("/v1/checkout/options?tier={TIER}&months={MONTHS}&country=BR")).await?;
        expect(status == 200, format!("options for BR {status}: {o}"))?;
        let mut paid = Vec::new();
        for (provider, prefix) in [("fake-dlocal", "/dlocal/phone/"), ("fake-ebanx", "/ebanx/phone/")] {
            let offer = o["offers"].as_array().and_then(|a| a.iter().find(|x| x["provider"] == provider));
            let pix = offer.and_then(|x| x["methods"].as_array()).and_then(|m| m.iter().find(|m| m["method"] == "pix"));
            let pix = pix.ok_or_else(|| format!("{provider} offers no Pix in BR: {o}"))?;
            expect(pix["currency"] == "BRL", format!("{provider}: Pix in {}", pix["currency"]))?;
            let mut payer = serde_json::Map::new();
            let asked = pix["identity_in_app"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("{provider}: no identity_in_app: {pix}"))?;
            for f in asked {
                let v = match f.as_str().unwrap_or("") {
                    "name" => PAYER_NAME,
                    "email" => PAYER_EMAIL,
                    "national_id" => PAYER_DOCUMENT,
                    other => return Err(format!("{provider} asks for {other}")),
                };
                payer.insert(f.as_str().unwrap_or("").to_string(), json!(v));
            }
            expect(!payer.is_empty(), format!("{provider}: no identity_in_app on its Pix: {pix}"))?;
            let p = st.checkout(provider, "pix", "browser", json!({"vat_country": "BR", "country": "BR", "payer": payer})).await?;
            // charged in reais, at the price the signed ladder publishes for the year in reais
            // (TESTREVIEW27 purchase.rs:585, :703)
            let year = ladder_year(st, TIER, "BRL").await?;
            expect(
                p.answer["currency"] == "BRL" && p.answer["amount_cents"].as_i64() == Some(year),
                format!("{provider}: a Pix of {} {}; the ladder's year is {year} BRL", p.answer["amount_cents"], p.answer["currency"]),
            )?;
            let url = p.answer["surface"]["url"].as_str().ok_or_else(|| format!("no page: {}", p.answer))?.to_string();
            let phone = st.phone_at(&st.page(&url).await?, prefix)?;
            let (status, page) = st.submit(&phone, &[("action", "authorize")]).await?;
            expect(status == 200, format!("{provider}: the fake phone answered {status}: {page}"))?;
            let poll = st.poll(&p.id, |v| v["status"] == "approved" && v["sealed_signup"].is_string()).await?;
            let su = signup(&p, &poll)?;
            expect(su["drive"]["id"].is_string(), format!("{provider}: no drive in the signup"))?;
            // what the provider itself charged: the ladder's year in reais, paid - not only what
            // the checkout's answer said it would charge (TESTREVIEW27 report 5)
            let (charged, currency, done) = st.local_charged(provider, &url).await?;
            expect(
                done && currency == "BRL" && charged == year,
                format!("{provider} charged {charged} {currency} (paid: {done}); the ladder's year is {year} BRL"),
            )?;
            // ... and the token server recorded that payment once, at what was charged
            let list = azctl(&["payments", "list", "--all"])?;
            let sale = events(&list, &p.id, "paid")?;
            expect(
                sale.len() == 1 && sale[0]["amount_cents"].as_i64() == Some(charged),
                format!("{provider}: the sale of {} recorded as {sale:?}; the provider charged {charged} BRL", p.id),
            )?;
            let (_, state) = st.json(st.http.get(format!("{}/_dev/state", st.sandbox))).await?;
            let seen = format!("{}{}{}", p.answer, poll, state);
            for secret in [PAYER_NAME, PAYER_EMAIL, PAYER_DOCUMENT] {
                expect(!seen.contains(secret), format!("{provider}: {secret} was answered or kept"))?;
            }
            paid.push(provider);
        }
        Ok(format!("paid through {}", paid.join(", ")))
    })
    .await;

    // 7. the books: every sale and reversal in the payment events and the tax journal
    s.run_text(
        "the payment events and the tax journal hold every sale and reversal, the chain verifies",
        || async {
            tick(st).await?;
            let (p, _) = first.clone().ok_or("no paid checkout")?;
            let sepa = returned.lock().unwrap_or_else(|x| x.into_inner()).clone();
            let back = charged_back
                .lock()
                .unwrap_or_else(|x| x.into_inner())
                .clone();
            let list = azctl(&["payments", "list", "--all"])?;
            expect(
                events(&list, &p.id, "paid")?.len() == 1,
                format!("the sale of {}", p.id),
            )?;
            expect(
                events(&list, &p.id, "refund")?.len() == 1,
                format!("the refund of {}", p.id),
            )?;
            let ret = events(&list, &sepa, "sepa_return")?;
            expect(
                ret.len() == 1 && ret[0]["open"] == true,
                format!("the open SEPA return of {sepa}: {ret:?}"),
            )?;
            let cb = events(&list, &back, "chargeback")?;
            expect(
                cb.len() == 1 && cb[0]["open"] == true,
                format!("the open chargeback of {back}: {cb:?}"),
            )?;
            let journal = azctl(&["finance", "journal"])?;
            expect(
                journal["verified"] == true,
                format!("the journal's chain: {}", journal["chain_error"]),
            )?;
            let entries = journal["entries"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("no entries in the journal: {journal}"))?;
            let of = |id: &str, kind: &str| {
                entries
                    .iter()
                    .filter(|e| e["checkout_id"] == id && e["kind"] == kind)
                    .count()
            };
            expect(
                of(&p.id, "sale") == 1 && of(&p.id, "reversal") == 1,
                format!("{}: sale and refund booked", p.id),
            )?;
            expect(
                of(&sepa, "reversal") == 1 && of(&back, "reversal") == 1,
                "the SEPA return and the chargeback booked".into(),
            )?;
            // TESTREVIEW27 (purchase.rs:1102): each reversal is booked at its own amount - the
            // provider's refund of EUR 10 at EUR 10 with its VAT, the SEPA return and the
            // chargeback at all of their sale
            let refund = events(&list, &p.id, "refund")?;
            expect(
                refund[0]["amount_cents"] == 1000,
                format!("the refund of {}: {}", p.id, refund[0]),
            )?;
            let back_of = entry_of(&entries, &p.id, "reversal")?;
            // at the sale's rate (TESTREVIEW27 purchase.rs:1471: the reversal's own rate made the
            // check circular)
            let sale_of = entry_of(&entries, &p.id, "sale")?;
            let rate = sale_of["rate_permille"].as_u64().unwrap_or(0) as u32;
            expect(rate > 0, format!("the sale's VAT rate: {sale_of}"))?;
            let want = azlin_tax::money::split_gross(-1000, rate);
            expect(
                cents(&back_of, "gross_cents") == -1000 && cents(&back_of, "vat_cents") == want.vat,
                format!("the refund's reversal: {back_of}"),
            )?;
            for id in [&sepa, &back] {
                let sale = entry_of(&entries, id, "sale")?;
                let reversal = entry_of(&entries, id, "reversal")?;
                expect(
                    cents(&reversal, "gross_cents") == -cents(&sale, "gross_cents")
                        && cents(&reversal, "vat_cents") == -cents(&sale, "vat_cents")
                        && cents(&sale, "gross_cents") > 0,
                    format!("{id}: the sale {sale} and its reversal {reversal}"),
                )?;
            }
            Ok(format!("{} journal entries, chain verified", entries.len()))
        },
    )
    .await;
    s
}
