//! `azctl test purchase`: the whole purchase on the running local stack, the way AzDrive and a
//! payer go through it, with the payment sandbox standing in for the providers. A signed price
//! ladder; a card declined then paid in the sandbox's fields; the signed webhook approving the
//! checkout; the sealed signup opened with the claim key; the period tokens issued and one
//! redeemed; a file in and out of the new drive; a renewal at the locked price; a monthly plan's
//! next month; a returned SEPA debit, a chargeback and a refund, each a reversal on its checkout;
//! the sales and reversals in the tax journal, whose chain verifies.

use std::time::{Duration, Instant};

use azlin_proto::s3req::S3Client;
use serde_json::{json, Value};

use super::dev_helpers::DevView;
use super::{send, Suite};
use crate::ctl::dev;

/// How long a webhook may take to change a checkout (the sandbox posts every quarter second).
const WEBHOOK_WAIT: Duration = Duration::from_secs(30);
/// The tier and prepaid months of the purchases.
const TIER: &str = "1TB";
const MONTHS: i64 = 12;

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

/// The running stack: the token server, the payment sandbox, an HTTP client that does not
/// follow redirects (the pages' 303s are what is checked).
struct Stack {
    http: reqwest::Client,
    token: String,
    sandbox: String,
}

/// One purchase: its checkout, its claim secret, what the token server answered.
#[derive(Clone)]
struct Purchase {
    id: String,
    secret: [u8; 32],
    answer: Value,
}

impl Stack {
    async fn json(&self, r: reqwest::RequestBuilder) -> Result<(u16, Value), String> {
        let r = r.timeout(Duration::from_secs(20)).send().await.map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let body = r.bytes().await.map_err(|e| e.to_string())?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    async fn post(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        self.json(self.http.post(format!("{}{path}", self.token)).json(&body)).await
    }

    async fn get(&self, path: &str) -> Result<(u16, Value), String> {
        self.json(self.http.get(format!("{}{path}", self.token))).await
    }

    /// A call to the sandbox (its pages' scripts and its dev switches).
    async fn sandbox(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        self.json(self.http.post(format!("{}{path}", self.sandbox)).json(&body)).await
    }

    /// The sandbox's Stripe-shaped API with its test key, a form body.
    async fn stripe_api(&self, method: reqwest::Method, path: &str, form: &[(&str, &str)]) -> Result<(u16, Value), String> {
        let (_, keys) = self.json(self.http.get(format!("{}/_dev/keys", self.sandbox))).await?;
        let key = keys["providers"]["fake-stripe"]["secret_key"].as_str().unwrap_or("").to_string();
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
    async fn submit(&self, url: &str, fields: &[(&str, &str)]) -> Result<(u16, String), String> {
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
        let location = r.headers().get("location").and_then(|v| v.to_str().ok()).map(String::from);
        let text = r.text().await.map_err(|e| e.to_string())?;
        Ok((status, location.unwrap_or(text)))
    }

    /// A dev switch of the sandbox.
    async fn switch(&self, name: &str) -> Result<(), String> {
        let (status, v) = self.sandbox("/_dev/switch", json!({ "name": name })).await?;
        expect(status == 200, format!("switch {name}: {status} {v}"))
    }

    /// A checkout through `provider` / `method` on `surface`, with `extra` fields.
    async fn checkout(&self, provider: &str, method: &str, surface: &str, extra: Value) -> Result<Purchase, String> {
        let (secret, public) = azlin_proto::claim::generate();
        let mut body = json!({"tier": TIER, "months": MONTHS, "provider": provider, "method": method,
                              "surface": surface, "claim_key": azlin_proto::b64(&public),
                              "withdrawal_consent": true, "vat_country": "DE", "country": "DE"});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                b.insert(k.clone(), v.clone());
            }
        }
        let (status, answer) = self.post("/v1/checkout", body).await?;
        expect(status == 201, format!("checkout {status}: {answer}"))?;
        let id = answer["checkout_id"].as_str().unwrap_or("").to_string();
        expect(id.starts_with("ck_"), format!("no checkout id: {answer}"))?;
        Ok(Purchase { id, secret, answer })
    }

    /// The checkout's poll answer once `done` holds, within [`WEBHOOK_WAIT`].
    async fn poll(&self, id: &str, done: impl Fn(&Value) -> bool) -> Result<Value, String> {
        let deadline = Instant::now() + WEBHOOK_WAIT;
        loop {
            let (status, v) = self.get(&format!("/v1/checkout/{id}")).await?;
            if status == 200 && done(&v) {
                return Ok(v);
            }
            if Instant::now() > deadline {
                return Err(format!("checkout {id} after {} s: {status} {v}", WEBHOOK_WAIT.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Pays a hosted Stripe-shaped page with a test card: the redirect back.
    async fn pay_card_page(&self, p: &Purchase, card: &str) -> Result<String, String> {
        let url = p.answer["surface"]["url"].as_str().ok_or_else(|| format!("no page: {}", p.answer))?;
        let (status, back) = self.submit(url, &[("card_number", card), ("exp", "12 / 34"), ("cvc", "123"), ("country", "DE")]).await?;
        expect(status == 303, format!("the card page answered {status}: {back}"))?;
        Ok(back)
    }
}

/// `azctl --env dev --json --yes <args>`: its document, or why it failed.
fn azctl(args: &[&str]) -> Result<Value, String> {
    let out = std::process::Command::new(dev::self_exe())
        .args(["--env", dev::DEV_ENV, "--json", "--yes"])
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if out.status.success() {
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
fn signup(p: &Purchase, poll: &Value) -> Result<Value, String> {
    let sealed = poll["sealed_signup"].as_str().ok_or_else(|| format!("no sealed_signup: {poll}"))?;
    let plain = azlin_proto::claim::open(&p.secret, &p.id, sealed).map_err(|e| e.to_string())?;
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

/// `n` period tokens of `checkout` issued with its issue key, the first redeemed on `drive`:
/// the drive's `period_until`.
async fn tokens(s: &Stack, checkout: &str, issue_key: &str, n: usize, drive: Option<(&str, &str)>) -> Result<String, String> {
    let (_, keys) = s.get("/v1/tokens/keys").await?;
    let k = keys["keys"]
        .as_array()
        .and_then(|a| a.iter().find(|k| k["tier"] == TIER))
        .cloned()
        .ok_or_else(|| format!("no {TIER} issuer key: {keys}"))?;
    let pem = k["public_key_pem"].as_str().unwrap_or("").to_string();
    let year = k["year"].as_i64().unwrap_or(0);
    let key_id = k["key_id"].as_str().unwrap_or("").to_string();
    let mut client = Vec::new();
    let mut blinded = Vec::new();
    for _ in 0..n {
        let (c, b) = azlin_token::blind::client_blind(&pem, TIER, year)?;
        client.push(c);
        blinded.push(b);
    }
    let body = json!({"checkout_id": checkout, "issue_key": issue_key, "key_id": key_id, "blinded": blinded});
    let (status, issued) = s.post("/v1/tokens/issue", body).await?;
    expect(status == 200, format!("issue {status}: {issued}"))?;
    let sigs: Vec<String> = issued["blind_signatures"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    expect(sigs.len() == n, format!("{} of {n} signatures", sigs.len()))?;
    let Some((drive, token)) = drive else {
        return Ok(format!("{n} issued"));
    };
    let (Some(first), Some(sig)) = (client.first(), sigs.first()) else {
        return Err("no token to redeem".into());
    };
    let (signature, randomizer) = azlin_token::blind::client_finalize(&pem, TIER, year, first, sig)?;
    let body = json!({"tier": TIER, "year": year, "nonce": first.nonce_hex, "signature": signature, "randomizer": randomizer});
    let r = s
        .json(s.http.post(format!("{}/v1/drives/{drive}/redeem", s.token)).bearer_auth(token).json(&body))
        .await?;
    expect(r.0 == 200, format!("redeem {}: {}", r.0, r.1))?;
    Ok(r.1["period_until"].to_string())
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
        signup["drive"]["location"]["endpoint"].as_str().unwrap_or(""),
        signup["drive"]["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

/// The token server's tick (a dev route): the tax journal posted, the price view read anew.
async fn tick(s: &Stack) -> Result<(), String> {
    let (status, v) = s.post("/v1/dev/tick", json!({})).await?;
    expect(status == 200, format!("tick {status}: {v}"))
}

/// The payment events of `checkout` of `kind` in `payments list --all`.
fn events(list: &Value, checkout: &str, kind: &str) -> Vec<Value> {
    list["events"]
        .as_array()
        .map(|a| a.iter().filter(|e| e["checkout_id"] == checkout && e["kind"] == kind).cloned().collect())
        .unwrap_or_default()
}

pub async fn run(view: &DevView) -> Suite {
    let mut s = Suite::new("purchase");
    let sandbox = std::env::var("AZLIN_PAY_SANDBOX")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| view.dev.pay_sandbox.clone())
        .unwrap_or_else(dev::sandbox_url);
    let http = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            s.run("an HTTP client", || async move { Err(e.to_string()) }).await;
            return s;
        }
    };
    let stack = Stack {
        http,
        token: std::env::var("AZLIN_TOKEN_URL").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| view.dev.token_url.clone()),
        sandbox,
    };
    let st = &stack;

    s.run("the payment sandbox runs and the token server offers its stand-ins", || async {
        let r = st.json(st.http.get(format!("{}/health", st.sandbox))).await?;
        expect(r.0 == 200 && r.1["test_only"] == true, format!("sandbox {}: {}", r.0, r.1))?;
        let (status, o) = st.get(&format!("/v1/checkout/options?tier={TIER}&months={MONTHS}&country=DE&currency=EUR")).await?;
        expect(status == 200, format!("options {status}: {o}"))?;
        let ids: Vec<&str> = o["offers"].as_array().map(|a| a.iter().filter_map(|x| x["provider"].as_str()).collect()).unwrap_or_default();
        expect(ids.contains(&"fake-stripe") && ids.contains(&"fake-gocardless"), format!("offers {ids:?}"))?;
        Ok(format!("offers {ids:?}, price {}", o["price"]["amount_cents"]))
    })
    .await;

    // the operator's signed ladder (`map key init`, `prices draft seed`, `prices apply`), read
    // by the token server at its next tick
    let ladder = std::sync::Mutex::new(0i64);
    s.run("a signed price ladder is what new customers buy from", || async {
        azctl(&["map", "key", "init"])?;
        azctl(&["prices", "draft", "seed"])?;
        azctl(&["prices", "apply", "decided"])?;
        tick(st).await?;
        let (status, tiers) = st.get("/v1/tiers").await?;
        let version = tiers["ladder"]["version"].as_i64().unwrap_or(0);
        expect(status == 200 && version >= 1, format!("tiers {status}: {}", tiers["ladder"]))?;
        *ladder.lock().unwrap_or_else(|p| p.into_inner()) = version;
        Ok(format!("ladder version {version}"))
    })
    .await;
    let version = *ladder.lock().unwrap_or_else(|p| p.into_inner());

    // 1. a card in the sandbox's fields (the popover's surface): declined, then paid
    let first: std::sync::Mutex<Option<(Purchase, Value)>> = std::sync::Mutex::new(None);
    s.run("a card declined then paid in the sandbox's fields approves the checkout through the signed webhook", || async {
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
        *first.lock().unwrap_or_else(|x| x.into_inner()) = Some((p.clone(), su));
        Ok(format!("checkout {} approved, amount {}", p.id, p.answer["amount_cents"]))
    })
    .await;
    let first = first.lock().unwrap_or_else(|x| x.into_inner()).clone();

    s.run("the paid months' period tokens are issued and one is redeemed on the new drive", || async {
        let (p, su) = first.clone().ok_or("no paid checkout")?;
        let key = su["period_tokens"]["issue_key"].as_str().ok_or_else(|| format!("{}", su["period_tokens"]))?;
        let drive = su["drive"]["id"].as_str().unwrap_or("");
        let token = su["drive_token"].as_str().unwrap_or("");
        let until = tokens(st, &p.id, key, MONTHS as usize, Some((drive, token))).await?;
        Ok(format!("{MONTHS} issued, the drive runs until {until}"))
    })
    .await;

    s.run("the new drive takes a file and gives it back", || async {
        let (_, su) = first.clone().ok_or("no paid checkout")?;
        let c = drive_client(&su);
        let data = b"a file bought through the payment sandbox".to_vec();
        let now = azinit::util::now();
        let r = send(&st.http, c.put_object(now, "Documents/bought.txt", data.clone(), "text/plain", vec![])).await.map_err(|e| e.to_string())?;
        expect(r.0 == 200, format!("put {} {}", r.0, String::from_utf8_lossy(&r.2)))?;
        let r = send(&st.http, c.get_object(now, "Documents/bought.txt", None, vec![])).await.map_err(|e| e.to_string())?;
        expect(r.0 == 200 && r.2 == data, format!("get {}", r.0))?;
        Ok("put and get, byte for byte".into())
    })
    .await;

    // 2. a renewal keeps the price its checkout locked
    s.run("a renewal pays the price its checkout locked and adds months to the same drive", || async {
        let (p, su) = first.clone().ok_or("no paid checkout")?;
        let key = su["period_tokens"]["issue_key"].as_str().unwrap_or("").to_string();
        let r = st.checkout("fake-stripe", "card", "page", json!({"renews": {"checkout_id": p.id, "issue_key": key}})).await?;
        expect(r.answer["amount_cents"] == p.answer["amount_cents"], format!("{} after {}", r.answer["amount_cents"], p.answer["amount_cents"]))?;
        expect(r.answer["price_lock"]["renews"] == p.id.as_str(), format!("lock {}", r.answer["price_lock"]))?;
        st.pay_card_page(&r, "4242424242424242").await?;
        let poll = st.poll(&r.id, |v| v["status"] == "approved" && v["sealed_signup"].is_string()).await?;
        let renewal = signup(&r, &poll)?;
        expect(renewal["renewal_of"] == p.id.as_str() && renewal["drive"].is_null(), format!("{renewal}"))?;
        let rkey = renewal["period_tokens"]["issue_key"].as_str().unwrap_or("");
        tokens(st, &r.id, rkey, 1, None).await?;
        Ok(format!("renewal {} at {}", r.id, r.answer["amount_cents"]))
    })
    .await;

    // 3. a monthly plan: the free month, then the next month paid when the sandbox advances it
    s.run("a monthly plan starts with its free month and the next month's charge adds a month", || async {
        let p = st.checkout("fake-stripe", "card", "page", json!({"recurring": true, "months": 1})).await?;
        st.pay_card_page(&p, "4242424242424242").await?;
        let poll = st.poll(&p.id, |v| v["status"] == "approved").await?;
        expect(poll["months_paid"] == 1 && poll["recurring"] == true, format!("{poll}"))?;
        let (status, v) = st.sandbox("/_dev/advance", json!({"provider": "fake-stripe", "months": 1})).await?;
        expect(status == 200 && v["charged"].as_i64().unwrap_or(0) >= 1, format!("advance {status}: {v}"))?;
        let poll = st.poll(&p.id, |v| v["months_paid"] == 2).await?;
        Ok(format!("plan {}: {} months", p.id, poll["months_paid"]))
    })
    .await;

    // 4. a SEPA debit through the GoCardless-shaped flow that the bank returns
    let returned = std::sync::Mutex::new(String::new());
    s.run("a SEPA debit the bank returns reverses its checkout", || async {
        st.switch("return_next_debit").await?;
        let p = st.checkout("fake-gocardless", "sepa_debit", "page", json!({})).await?;
        let url = p.answer["surface"]["url"].as_str().ok_or_else(|| format!("{}", p.answer))?.to_string();
        let (status, page) = st.submit(&url, &[("holder", "Test Holder"), ("iban", "DE89 3704 0044 0532 0130 00")]).await?;
        expect(status == 200 && page.contains("mandate"), format!("details {status}"))?;
        let (status, _) = st.submit(&format!("{url}/mandate"), &[]).await?;
        expect(status == 200, format!("mandate {status}"))?;
        let (status, back) = st.submit(&format!("{url}/bank"), &[("decision", "confirm")]).await?;
        expect(status == 303, format!("bank {status}: {back}"))?;
        st.poll(&p.id, |v| v["status"] == "approved").await?;
        let poll = st.poll(&p.id, |v| v["status"] == "reversed").await?;
        *returned.lock().unwrap_or_else(|x| x.into_inner()) = p.id.clone();
        Ok(format!("checkout {} {}", p.id, poll["status"]))
    })
    .await;

    // 5. a card payment charged back
    let charged_back = std::sync::Mutex::new(String::new());
    s.run("a chargeback reverses the card payment's checkout", || async {
        st.switch("chargeback_next").await?;
        let p = st.checkout("fake-stripe", "card", "page", json!({})).await?;
        st.pay_card_page(&p, "4242424242424242").await?;
        st.poll(&p.id, |v| v["status"] == "approved").await?;
        st.poll(&p.id, |v| v["status"] == "reversed").await?;
        *charged_back.lock().unwrap_or_else(|x| x.into_inner()) = p.id.clone();
        Ok(format!("checkout {} reversed", p.id))
    })
    .await;

    // 6. a refund made at the provider (its dashboard: here the sandbox's API with its key)
    s.run("a refund made at the provider is recorded on its checkout", || async {
        let (p, _) = first.clone().ok_or("no paid checkout")?;
        let secret = p.answer["surface"]["client_secret"].as_str().unwrap_or("");
        let session = secret.split("_secret_").next().unwrap_or("");
        let (status, cs) = st.stripe_api(reqwest::Method::GET, &format!("/v1/checkout/sessions/{session}"), &[]).await?;
        let pi = cs["payment_intent"].as_str().ok_or_else(|| format!("session {status}: {cs}"))?.to_string();
        let (status, refund) = st.stripe_api(reqwest::Method::POST, "/v1/refunds", &[("payment_intent", pi.as_str()), ("amount", "1000")]).await?;
        expect(status == 200, format!("refund {status}: {refund}"))?;
        st.poll(&p.id, |v| v["status"] == "reversed").await?;
        Ok(format!("refund {} on {}", refund["id"], p.id))
    })
    .await;

    // 7. the books: every sale and reversal in the payment events and the tax journal
    s.run("the payment events and the tax journal hold every sale and reversal, the chain verifies", || async {
        tick(st).await?;
        let (p, _) = first.clone().ok_or("no paid checkout")?;
        let sepa = returned.lock().unwrap_or_else(|x| x.into_inner()).clone();
        let back = charged_back.lock().unwrap_or_else(|x| x.into_inner()).clone();
        let list = azctl(&["payments", "list", "--all"])?;
        expect(events(&list, &p.id, "paid").len() == 1, format!("the sale of {}", p.id))?;
        expect(events(&list, &p.id, "refund").len() == 1, format!("the refund of {}", p.id))?;
        let ret = events(&list, &sepa, "sepa_return");
        expect(ret.len() == 1 && ret[0]["open"] == true, format!("the open SEPA return of {sepa}: {ret:?}"))?;
        let cb = events(&list, &back, "chargeback");
        expect(cb.len() == 1 && cb[0]["open"] == true, format!("the open chargeback of {back}: {cb:?}"))?;
        let journal = azctl(&["finance", "journal"])?;
        expect(journal["verified"] == true, format!("the journal's chain: {}", journal["chain_error"]))?;
        let entries = journal["entries"].as_array().cloned().unwrap_or_default();
        let of = |id: &str, kind: &str| entries.iter().filter(|e| e["checkout_id"] == id && e["kind"] == kind).count();
        expect(of(&p.id, "sale") == 1 && of(&p.id, "reversal") == 1, format!("{}: sale and refund booked", p.id))?;
        expect(of(&sepa, "reversal") == 1 && of(&back, "reversal") == 1, "the SEPA return and the chargeback booked".into())?;
        Ok(format!("{} journal entries, chain verified", entries.len()))
    })
    .await;
    s
}
