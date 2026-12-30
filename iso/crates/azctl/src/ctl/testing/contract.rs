//! `azctl test contract`: the token server's side of the contract with AzDrive's "Buy storage",
//! checked over HTTP against the running stack. The options and the tiers answer in the buyer's
//! country and currency (the signed ladder's own rows), a sanctioned country is refused before
//! anything is ordered, the methods come in the country's order and only as the operator switched
//! them on, and the payer's details a provider's API wants are asked for by name, passed through
//! once and then found nowhere: not in any table of the control database, not in any file of the
//! stack (its logs, its databases' files, the Workers' state, the notices sent) and not in any
//! answer. azul's scripts/azlin_token_conformance.py (section 21) is the app's copy of the same
//! contract and runs against the same server.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use azul_pay_methods::Registry;

use super::dev_helpers::DevView;
use super::purchase::{
    expect, signup, tick, with_price, Stack, PAYER_DOCUMENT, PAYER_EMAIL, PAYER_NAME,
};
use super::Suite;

/// The order the app shows first (the smallest tier, one month) and the options' query for a country.
const TIER: &str = "100GB";
const SURFACES: &str = "fields,page,browser,paper";
/// The details a method's `needs_identity` / `identity_in_app` may name.
const PAYER_FIELDS: [&str; 6] = ["name", "email", "national_id", "phone", "tax_id", "address"];
/// Countries the EU's sanctions close, and countries that are sold to (never refused by default).
const SANCTIONED: [&str; 3] = ["RU", "BY", "KP"];
const SOLD_TO: [&str; 5] = ["US", "GB", "CH", "BR", "DE"];
/// How much of a stack file the scan reads at once: a big file (a node's volume, a database)
/// is read whole in pieces, never skipped.
const PIECE: usize = 1 << 20;

/// The non-cash methods of an options answer: `(provider, method JSON)`; an answer without its
/// `offers`, or an offer without its `methods`, is an error (it was a list of none, and every
/// check over it passed).
fn methods_of(options: &Value) -> Result<Vec<(String, Value)>, String> {
    let mut out = Vec::new();
    let offers = options["offers"]
        .as_array()
        .ok_or_else(|| format!("no offers in {options}"))?;
    for offer in offers {
        let provider = offer["provider"].as_str().unwrap_or("").to_string();
        if provider == "cash" {
            continue;
        }
        let methods = offer["methods"]
            .as_array()
            .ok_or_else(|| format!("{provider}: no methods in {offer}"))?;
        for m in methods {
            out.push((provider.clone(), m.clone()));
        }
    }
    Ok(out)
}

/// The strings of a JSON list (`identity_in_app`).
fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Every form a test payer's detail may be stored in: as given, in either case, the document
/// with its punctuation (`530.333.155-50`) or without, the e-mail URL-encoded (TESTREVIEW27
/// contract.rs:58: only the exact strings were searched).
fn payer_forms() -> Vec<(&'static str, String)> {
    let doc = PAYER_DOCUMENT;
    let cpf = if doc.len() == 11 {
        format!("{}.{}.{}-{}", &doc[..3], &doc[3..6], &doc[6..9], &doc[9..])
    } else {
        doc.to_string()
    };
    vec![
        (PAYER_NAME, PAYER_NAME.to_lowercase()),
        (PAYER_EMAIL, PAYER_EMAIL.to_lowercase()),
        (PAYER_EMAIL, PAYER_EMAIL.replace('@', "%40").to_lowercase()),
        // a JSON writer that escapes the `@` (TESTREVIEW27 contract.rs:107)
        (
            PAYER_EMAIL,
            PAYER_EMAIL.replace('@', "\\u0040").to_lowercase(),
        ),
        (PAYER_DOCUMENT, doc.to_string()),
        (PAYER_DOCUMENT, cpf),
    ]
}

/// Whether `text` holds any of the test payer's details, in any form [`payer_forms`] names.
fn holds_payer(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    payer_forms()
        .into_iter()
        .find(|(_, form)| lower.contains(form.as_str()))
        .map(|(detail, _)| detail)
}

/// The test payer's value of `field`.
fn payer_value(field: &str) -> Option<&'static str> {
    match field {
        "name" => Some(PAYER_NAME),
        "email" => Some(PAYER_EMAIL),
        "national_id" => Some(PAYER_DOCUMENT),
        _ => None,
    }
}

/// Every regular file under `dir` (no symlinks followed), whatever its size. A directory or an
/// entry that cannot be read is an error - a scan that skipped it could not vouch for it - and
/// one gone while the scan ran held nothing (TESTREVIEW27 contract.rs:107: files over 64 MiB and
/// unreadable directories were skipped silently).
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if gone(&e) => return Ok(()),
        Err(e) => return Err(format!("{} could not be listed: {e}", dir.display())),
    };
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("an entry of {} could not be read: {e}", dir.display()))?;
        let path = entry.path();
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if meta.is_dir() {
            files_under(&path, out)?;
        } else if meta.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// Which of the test payer's details the file at `path` holds, if any ([`holds_payer`]): read in
/// pieces of [`PIECE`] with an overlap as long as the longest form, so no form is cut between two
/// pieces and a file of any size is read whole. A file gone meanwhile holds nothing; one that
/// cannot be read is an error.
fn file_holds_payer(path: &Path) -> Result<Option<&'static str>, String> {
    use std::io::Read;
    let overlap = payer_forms()
        .iter()
        .map(|(_, form)| form.len())
        .max()
        .unwrap_or(0);
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} could not be read: {e}", path.display())),
    };
    let mut piece = vec![0u8; PIECE];
    let mut window: Vec<u8> = Vec::new();
    loop {
        let n = file
            .read(&mut piece)
            .map_err(|e| format!("{} could not be read: {e}", path.display()))?;
        if n == 0 {
            return Ok(None);
        }
        window.extend_from_slice(&piece[..n]);
        if let Some(d) = holds_payer(&String::from_utf8_lossy(&window)) {
            return Ok(Some(d));
        }
        let keep = window.len().min(overlap);
        window.drain(..window.len() - keep);
    }
}

/// The stack's directories whose files the payer's details must not reach: the environment's
/// state (the control database's files, the token server's and the sandbox's logs) and the local
/// stack's (`AZLIN_LOCAL_STATE`: the Workers' logs and state, the notices).
fn stack_dirs() -> Vec<PathBuf> {
    let dev = crate::ctl::dev::state_dir();
    match crate::ctx::var_os("AZLIN_LOCAL_STATE").map(PathBuf::from) {
        // the local stack keeps the environment's state inside its own
        Some(local) if dev.starts_with(&local) => vec![local],
        Some(local) => vec![dev, local],
        None => vec![dev],
    }
}

pub async fn run(view: &DevView) -> Suite {
    let mut s = Suite::new("contract");
    let stack = match Stack::of(view) {
        Ok(st) => st,
        Err(e) => {
            s.run_text("an HTTP client", || async move { Err(e) }).await;
            return s;
        }
    };
    let st = &stack;
    let registry = match Registry::builtin() {
        Ok(r) => r,
        Err(e) => {
            let why = format!("the payment methods registry: {:?}", e.problems);
            s.run_text("the payment methods registry", || async move { Err(why) })
                .await;
            return s;
        }
    };
    let reg = &registry;
    let options = |country: &str, currency: &str| {
        format!("/v1/checkout/options?tier={TIER}&months=1&country={country}&currency={currency}&surfaces={SURFACES}")
    };

    // 1. Poland: the answer names the country and the currency, the price is in zloty
    let poland = std::sync::Mutex::new(Value::Null);
    s.run_text(
        "the options for a buyer in Poland answer for PL in zloty",
        || async {
            tick(st).await?;
            let (status, o) = st.get(&options("PL", "PLN")).await?;
            expect(status == 200, format!("options {status}: {o}"))?;
            expect(
                o["country"] == "PL" && o["currency"] == "PLN",
                format!("answered for {} in {}", o["country"], o["currency"]),
            )?;
            expect(
                o["price"]["currency"] == "PLN",
                format!("the price: {}", o["price"]),
            )?;
            *poland.lock().unwrap_or_else(|p| p.into_inner()) = o.clone();
            Ok(format!(
                "price {} PLN minor units",
                o["price"]["amount_cents"]
            ))
        },
    )
    .await;
    let pl = poland.lock().unwrap_or_else(|p| p.into_inner()).clone();

    // 2. the country's order of use, and nothing it does not list
    s.run_text(
        "every method is ranked and comes in Poland's order of use",
        || async {
            let prefer = reg
                .country("PL")
                .map(|c| c.prefer.clone())
                .ok_or("the registry has no Poland")?;
            let mut found: Vec<(i64, String)> = Vec::new();
            for (provider, m) in methods_of(&pl)? {
                let rank = m["rank"]
                    .as_i64()
                    .ok_or_else(|| format!("{provider} {}: no rank", m["method"]))?;
                found.push((rank, m["method"].as_str().unwrap_or("").to_string()));
            }
            expect(!found.is_empty(), format!("no method for Poland: {pl}"))?;
            found.sort();
            let shown: Vec<&str> = found.iter().map(|(_, m)| m.as_str()).collect();
            let listed: Vec<&str> = prefer
                .iter()
                .map(String::as_str)
                .filter(|m| shown.contains(m))
                .collect();
            let mut once = shown.clone();
            once.dedup();
            expect(
                once == listed,
                format!("shown {once:?}, Poland's order {listed:?}"),
            )?;
            expect(
                shown.iter().all(|m| prefer.iter().any(|p| p == m)),
                format!("{shown:?} has one Poland does not list"),
            )?;
            Ok(format!("{once:?}"))
        },
    )
    .await;

    s.run_text(
        "every method is in zloty at the options' price, no direct debit in zloty",
        || async {
            let price = pl["price"]["amount_cents"].as_i64().ok_or("no price")?;
            for (provider, m) in methods_of(&pl)? {
                expect(
                    m["currency"] == "PLN",
                    format!("{provider} {} in {}", m["method"], m["currency"]),
                )?;
                expect(
                    m["amount_cents"].as_i64() == Some(price),
                    format!(
                        "{provider} {} at {} for {price}",
                        m["method"], m["amount_cents"]
                    ),
                )?;
                expect(
                    m["method"] != "sepa_debit",
                    format!("{provider} offers SEPA Direct Debit in zloty"),
                )?;
            }
            Ok(format!("{price}"))
        },
    )
    .await;

    s.run_text("each method names what its provider learns of the payer and what the app asks, never an address", || async {
        for country in ["PL", "BR", "DE"] {
            let (status, o) = st.get(&options(country, "")).await?;
            expect(status == 200, format!("options {country} {status}: {o}"))?;
            for (provider, m) in methods_of(&o)? {
                let learns = names(&m["needs_identity"]);
                let in_app = names(&m["identity_in_app"]);
                let what = format!("{country} {provider} {}", m["method"]);
                expect(m["needs_identity"].is_array() && m["identity_in_app"].is_array(), format!("{what}: no identity lists"))?;
                expect(learns.iter().chain(&in_app).all(|f| PAYER_FIELDS.contains(&f.as_str())), format!("{what}: unknown detail in {learns:?} {in_app:?}"))?;
                expect(in_app.iter().all(|f| learns.contains(f)), format!("{what}: asks {in_app:?} beyond {learns:?}"))?;
                expect(!in_app.iter().any(|f| f == "address"), format!("{what}: the app would ask an address"))?;
            }
        }
        Ok("PL, BR, DE".into())
    })
    .await;

    // the operator's switches (PROVIDER_<ID>_METHODS, as the sandbox hands them to the stack) and
    // the registry's routes: a method is offered only through a provider that carries it and
    // only where the operator switched it on
    s.run_text(
        "a method is offered only where the operator switched it on and the provider carries it",
        || async {
            let (_, keys) = st
                .json(st.http.get(format!("{}/_dev/keys", st.sandbox)))
                .await?;
            let mut checked = 0;
            for country in ["PL", "BR", "DE", "NL", "CH"] {
                let (_, o) = st.get(&options(country, "")).await?;
                for (provider, m) in methods_of(&o)? {
                    let method = m["method"].as_str().unwrap_or("");
                    let real = provider.trim_start_matches("fake-");
                    expect(
                        reg.routes_of(method).any(|r| r.provider == real),
                        format!("{provider} carries no {method}"),
                    )?;
                    let on = names(&keys["providers"][provider.as_str()]["methods"]);
                    expect(
                        on.is_empty() || on.iter().any(|x| x == method),
                        format!("{country}: {provider} {method} is not switched on ({on:?})"),
                    )?;
                    checked += 1;
                }
            }
            Ok(format!("{checked} offers checked"))
        },
    )
    .await;

    // TESTREVIEW27 contract.rs:256 (stripe_methods_switched_off_are_not_offered): the check
    // above passes whenever a provider's switches are empty, which Stripe's always are in the
    // stack. Here one of Stripe's methods is switched off (the token server restarted with the
    // others named), and it is not offered while the others still are; the stack's own token
    // server comes back after, whatever the check found.
    s.run_text(
        "stripe_methods_switched_off_are_not_offered: a Stripe method switched off is offered nowhere",
        || async {
            let (status, o) = st.get(&options("DE", "")).await?;
            expect(status == 200, format!("options DE {status}: {o}"))?;
            let stripe: Vec<String> = methods_of(&o)?
                .into_iter()
                .filter(|(p, _)| p.trim_start_matches("fake-") == "stripe")
                .filter_map(|(_, m)| m["method"].as_str().map(str::to_string))
                .collect();
            let provider = methods_of(&o)?
                .into_iter()
                .map(|(p, _)| p)
                .find(|p| p.trim_start_matches("fake-") == "stripe")
                .ok_or("Stripe offers nothing in DE")?;
            expect(
                stripe.len() >= 2,
                format!("Stripe offers {stripe:?} in DE: one to switch off, one to keep"),
            )?;
            let off = stripe[0].clone();
            let keep: Vec<String> = stripe[1..].to_vec();
            let offered_after = |methods: Vec<(String, String)>| async move {
                // one that is not running (a start before failed) is fine to start
                match super::dev_helpers::stop_token() {
                    Ok(_) => {}
                    Err(e) if e.contains("nothing to stop") => {}
                    Err(e) => return Err(e),
                }
                super::dev_helpers::start_token_with(view, &methods).map_err(|e| e.to_string())?;
                for _ in 0..60 {
                    if let Ok((200, o)) = st.get(&options("DE", "")).await {
                        return Ok::<Value, String>(o);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err("the token server does not answer after its restart".to_string())
            };
            let found = offered_after(vec![(provider.clone(), keep.join(","))]).await;
            // the stack's own token server, whatever was found
            let back = offered_after(Vec::new()).await;
            let o = found?;
            back.map_err(|e| format!("the stack's token server: {e}"))?;
            let now: Vec<String> = methods_of(&o)?
                .into_iter()
                .filter(|(p, _)| *p == provider)
                .filter_map(|(_, m)| m["method"].as_str().map(str::to_string))
                .collect();
            expect(
                !now.contains(&off),
                format!("{off} is switched off and still offered: {now:?}"),
            )?;
            expect(
                keep.iter().all(|m| now.contains(m)),
                format!("the methods switched on are {keep:?}, offered {now:?}"),
            )?;
            Ok(format!("{off} off: {now:?} offered"))
        },
    )
    .await;

    // 3. the tiers in the country's currency are the signed ladder's rows
    s.run_text(
        "the tiers for Poland are the signed ladder's zloty rows at the options' price",
        || async {
            let (status, tiers) = st.get("/v1/tiers?country=PL").await?;
            expect(status == 200, format!("tiers {status}: {tiers}"))?;
            let signed = super::purchase::azctl(&["prices", "show"])?;
            let version = signed["active"]["version"]
                .as_i64()
                .ok_or("no active ladder")?;
            expect(
                tiers["ladder"]["version"].as_i64() == Some(version),
                format!(
                    "tiers of version {}, signed {version}",
                    tiers["ladder"]["version"]
                ),
            )?;
            let rows = signed["active"]["tiers"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("no tiers in the signed ladder: {signed}"))?;
            let list = tiers["tiers"]
                .as_array()
                .cloned()
                .ok_or_else(|| format!("no tiers in {tiers}"))?;
            expect(!list.is_empty(), "no tiers".into())?;
            for t in &list {
                let id = t["id"].as_str().unwrap_or("");
                expect(t["currency"] == "PLN", format!("{id} in {}", t["currency"]))?;
                let row = rows
                    .iter()
                    .find(|r| r["id"] == id)
                    .ok_or_else(|| format!("{id} is not in the signed ladder"))?;
                let pln = &row["prices"]["PLN"];
                expect(
                    t["price_cents_month"] == pln["month_cents"]
                        && t["price_cents_year"] == pln["year_cents"],
                    format!(
                        "{id}: {} / {} against the signed {pln}",
                        t["price_cents_month"], t["price_cents_year"]
                    ),
                )?;
            }
            let first = list
                .iter()
                .find(|t| t["id"] == TIER)
                .ok_or("no 100GB tier")?;
            expect(
                first["price_cents_month"] == pl["price"]["amount_cents"],
                format!(
                    "100GB at {} against the options' {}",
                    first["price_cents_month"], pl["price"]["amount_cents"]
                ),
            )?;
            Ok(format!("ladder {version}, {} tiers", list.len()))
        },
    )
    .await;

    // 4. sanctions only: the options, the tiers and a checkout
    s.run_text("a sanctioned country is 403 blocked_country on the options, the tiers and a checkout", || async {
        for c in SANCTIONED {
            for path in [options(c, ""), format!("/v1/tiers?country={c}")] {
                let (status, v) = st.get(&path).await?;
                expect(status == 403 && v["error"] == "blocked_country", format!("{path}: {status} {v}"))?;
                expect(v["message"].as_str().is_some_and(|m| m.contains(c)), format!("{path}: no sentence naming {c}: {v}"))?;
            }
            let (_, public) = azlin_proto::claim::generate();
            let order = json!({"tier": TIER, "months": 1, "method": "card", "vat_country": c, "country": c,
                               "withdrawal_consent": true, "claim_key": azlin_proto::b64(&public)});
            let order = with_price(&st.http, &st.token, order).await?;
            let (status, v) = st.post("/v1/checkout", order).await?;
            expect(status == 403 && v["error"] == "blocked_country", format!("a checkout from {c}: {status} {v}"))?;
        }
        Ok(format!("{SANCTIONED:?}"))
    })
    .await;

    s.run_text(
        "the US, the UK, Switzerland, Brazil and Germany are sold to",
        || async {
            for c in SOLD_TO {
                for path in [options(c, ""), format!("/v1/tiers?country={c}")] {
                    let (status, v) = st.get(&path).await?;
                    expect(status == 200, format!("{path}: {status} {v}"))?;
                }
            }
            Ok(format!("{SOLD_TO:?}"))
        },
    )
    .await;

    // 5. the payer's details: asked for by name, passed through once, kept nowhere
    let brazil = std::sync::Mutex::new(None::<(String, String, Vec<String>)>);
    s.run_text("a method that asks the app for the payer's details names each one it lacks", || async {
        let (status, o) = st.get(&options("BR", "BRL")).await?;
        expect(status == 200, format!("options BR {status}: {o}"))?;
        let (provider, m) = methods_of(&o)?
            .into_iter()
            .find(|(_, m)| !names(&m["identity_in_app"]).is_empty())
            .ok_or_else(|| format!("no method asks the app for details in Brazil: {o}"))?;
        let method = m["method"].as_str().unwrap_or("").to_string();
        let asked = names(&m["identity_in_app"]);
        let order = |payer: Value| {
            let (_, public) = azlin_proto::claim::generate();
            json!({"tier": "1TB", "months": 12, "provider": provider, "method": method, "surface": "browser",
                   "vat_country": "BR", "country": "BR", "withdrawal_consent": true,
                   "claim_key": azlin_proto::b64(&public), "payer": payer})
        };
        let (status, v) = st.post("/v1/checkout", order(Value::Null)).await?;
        expect(status == 400 && v["error"] == "payer_required", format!("no payer: {status} {v}"))?;
        for f in &asked {
            expect(v["message"].as_str().is_some_and(|m| m.contains(f.as_str())), format!("the answer does not name {f}: {v}"))?;
        }
        // all but the last: the answer names the last one
        let mut partial = serde_json::Map::new();
        for f in asked.iter().take(asked.len().saturating_sub(1)) {
            partial.insert(f.clone(), json!(payer_value(f).ok_or_else(|| format!("asks for {f}"))?));
        }
        let last = asked.last().cloned().ok_or("the method asks for nothing")?;
        let (status, v) = st.post("/v1/checkout", order(Value::Object(partial.clone()))).await?;
        expect(status == 400 && v["error"] == "payer_required" && v["message"].as_str().is_some_and(|m| m.contains(&last)), format!("without {last}: {status} {v}"))?;
        expect(holds_payer(&v.to_string()).is_none(), format!("a refusal echoed a value: {v}"))?;
        let mut full = partial.clone();
        full.insert(last.clone(), json!(payer_value(&last).ok_or_else(|| format!("asks for {last}"))?));
        let mut extra = full.clone();
        extra.insert("phone".into(), json!("+55 11 5555 0000"));
        let (status, v) = st.post("/v1/checkout", order(Value::Object(extra))).await?;
        expect(status == 400 && v["error"] == "payer_unexpected" && v["message"].as_str().is_some_and(|m| m.contains("phone")), format!("with a phone too: {status} {v}"))?;
        if asked.iter().any(|f| f == "email") {
            let mut bad = full.clone();
            bad.insert("email".into(), json!("not an address"));
            let (status, v) = st.post("/v1/checkout", order(Value::Object(bad))).await?;
            expect(status == 400 && v["error"] == "payer_invalid" && v["message"].as_str().is_some_and(|m| m.contains("email")), format!("a malformed email: {status} {v}"))?;
            expect(holds_payer(&v.to_string()).is_none(), format!("a refusal echoed a value: {v}"))?;
        }
        *brazil.lock().unwrap_or_else(|p| p.into_inner()) = Some((provider.clone(), method.clone(), asked.clone()));
        Ok(format!("{provider} {method} asks {asked:?}"))
    })
    .await;
    let asking = brazil.lock().unwrap_or_else(|p| p.into_inner()).clone();

    s.run_text("an anonymous method takes no payer details", || async {
        let (_, o) = st.get(&options("DE", "")).await?;
        let card = methods_of(&o)?.into_iter().find(|(_, m)| m["method"] == "card" && names(&m["identity_in_app"]).is_empty());
        let (provider, m) = card.ok_or_else(|| format!("no card without details in Germany: {o}"))?;
        let surface = m["surfaces"].as_array().and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("page").to_string();
        let (_, public) = azlin_proto::claim::generate();
        let order = json!({"tier": "1TB", "months": 12, "provider": provider, "method": "card", "surface": surface,
                           "vat_country": "DE", "country": "DE", "withdrawal_consent": true,
                           "claim_key": azlin_proto::b64(&public), "payer": {"name": PAYER_NAME}});
        let (status, v) = st.post("/v1/checkout", order).await?;
        expect(status == 400 && v["error"] == "payer_unexpected", format!("a card with a name: {status} {v}"))?;
        let (_, public) = azlin_proto::claim::generate();
        let cash = json!({"tier": "1TB", "months": 12, "method": "cash", "vat_country": "DE", "country": "DE",
                          "withdrawal_consent": true, "claim_key": azlin_proto::b64(&public), "payer": {"name": PAYER_NAME}});
        let (status, v) = st.post("/v1/checkout", cash).await?;
        expect(status == 400 && v["error"] == "payer_unexpected", format!("cash with a name: {status} {v}"))?;
        Ok(format!("{provider} card and cash refuse a name"))
    })
    .await;

    s.run_text(
        "with exactly those details the checkout is paid, approved and no answer holds them",
        || async {
            let (provider, method, asked) = asking
                .clone()
                .ok_or("no method that asks (an earlier check failed)")?;
            let mut payer = serde_json::Map::new();
            for f in &asked {
                payer.insert(
                    f.clone(),
                    json!(payer_value(f).ok_or_else(|| format!("asks for {f}"))?),
                );
            }
            let p = st
                .checkout(
                    &provider,
                    &method,
                    "browser",
                    json!({"vat_country": "BR", "country": "BR", "payer": payer}),
                )
                .await?;
            expect(
                holds_payer(&p.answer.to_string()).is_none(),
                format!("the checkout's answer holds the payer: {}", p.answer),
            )?;
            let url = p.answer["surface"]["url"]
                .as_str()
                .ok_or_else(|| format!("no page: {}", p.answer))?
                .to_string();
            let prefix = format!("/{}/phone/", provider.trim_start_matches("fake-"));
            let phone = st.phone_at(&st.page(&url).await?, &prefix)?;
            let (status, page) = st.submit(&phone, &[("action", "authorize")]).await?;
            expect(
                status == 200,
                format!("the fake phone answered {status}: {page}"),
            )?;
            let poll = st
                .poll(&p.id, |v| {
                    v["status"] == "approved" && v["sealed_signup"].is_string()
                })
                .await?;
            expect(
                holds_payer(&poll.to_string()).is_none(),
                format!("the poll holds the payer: {poll}"),
            )?;
            let su = signup(&p, &poll)?;
            expect(
                su["drive"]["id"].is_string(),
                "no drive in the signup".into(),
            )?;
            tick(st).await?;
            Ok(format!("{} approved through {provider} {method}", p.id))
        },
    )
    .await;

    s.run_text(
        "the payer's details are in no table of the control database",
        || async {
            let ctl = view.ctl();
            let tables = ctl
                .client
                .query(
                    "select name from sqlite_master where type = 'table'",
                    vec![],
                )
                .await
                .map_err(|e| e.to_string())?;
            let mut rows = 0usize;
            for t in tables.iter().map(|r| r.str("name")) {
                let all = ctl
                    .client
                    .query(&format!("select * from \"{}\"", t.replace('"', "")), vec![])
                    .await
                    .map_err(|e| format!("{t}: {e}"))?;
                for r in &all.rows {
                    rows += 1;
                    let text = r
                        .iter()
                        .map(|v| v.to_json().to_string())
                        .collect::<Vec<_>>()
                        .join(" ");
                    if let Some(d) = holds_payer(&text) {
                        return Err(format!("table {t} holds {d}"));
                    }
                }
            }
            Ok(format!("{} tables, {rows} rows", tables.rows.len()))
        },
    )
    .await;

    s.run_text(
        "the payer's details are in no file of the stack: no log, no database file, no notice",
        || async {
            let mut files = Vec::new();
            for d in stack_dirs() {
                // a directory this check cannot read is one it cannot vouch for
                files_under(&d, &mut files)?;
            }
            expect(!files.is_empty(), "no stack files found".into())?;
            for f in &files {
                if let Some(d) = file_holds_payer(f)? {
                    return Err(format!("{} holds {d}", f.display()));
                }
            }
            Ok(format!("{} files", files.len()))
        },
    )
    .await;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The payer's details are found in every form a file may hold them in, and an unrelated
    /// text holds none.
    #[test]
    fn payer_details_in_no_normalized_form() {
        for text in [
            "name=ANA TESTPAGADORA",
            "{\"email\":\"Ana.D37@Example.Test\"}",
            "redirect?email=ana.d37%40example.test",
            "cpf: 530.333.155-50",
            "document 53033315550",
            "{\"email\":\"ana.d37\\u0040example.test\"}",
        ] {
            assert!(holds_payer(text).is_some(), "{text}");
        }
        assert_eq!(holds_payer("checkout ck_1 approved for 100GB"), None);
    }

    /// TESTREVIEW27 (contract.rs:107): a file is read whole, also past one piece - a detail cut
    /// by a piece's end is found - and a big file is read, not skipped; every file of a
    /// directory tree is listed.
    #[test]
    fn a_stack_file_is_read_whole_whatever_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("logs").join("old");
        std::fs::create_dir_all(&inner).unwrap();
        // the e-mail straddles the first piece's end, in a file bigger than one piece
        let mut big = vec![b'x'; PIECE - 5];
        big.extend_from_slice(PAYER_EMAIL.as_bytes());
        big.extend(std::iter::repeat_n(b'y', PIECE));
        let file = inner.join("token.log");
        std::fs::write(&file, &big).unwrap();
        std::fs::write(dir.path().join("clean.log"), "checkout approved").unwrap();
        let mut files = Vec::new();
        files_under(dir.path(), &mut files).unwrap();
        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(file_holds_payer(&file), Ok(Some(PAYER_EMAIL)));
        assert_eq!(file_holds_payer(&dir.path().join("clean.log")), Ok(None));
        assert_eq!(
            file_holds_payer(&dir.path().join("gone.log")),
            Ok(None),
            "a file gone meanwhile holds nothing"
        );
    }
}
