//! The watcher as a Cloudflare Worker: `azlin_proto::watcher` on a cron trigger. Each
//! run sends the due notices to Discord and to the second channels (a plain webhook, e-mail
//! through Cloudflare's `send_email` binding `ALERT_MAIL`), pings healthchecks.io (the dead-man
//! switch) and logs what went wrong. `GET /status.json` serves the status page's data.
//!
//! The URLs, the mail addresses and the tokens are Worker secrets (`azctl secrets push watcher`),
//! never `[vars]`: a webhook URL is a capability, and the ping URL could keep the dead-man switch
//! quiet. The Workers runtime hands secrets and vars over alike, so azctl's tests check that
//! wrangler.toml names none of them.

// a panic drops the isolate: no panic paths (ENTERPRISE27 n12)
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::future::Future;
use std::pin::Pin;

use azlin_proto::alerts::{self, Notice, SecondMode};
use azlin_proto::hrana::{Client, HttpPost};
use azlin_proto::watcher;
use worker::{
    console_error, console_log, event, AbortController, Context, Delay, Env, Fetch, Headers,
    Method, Request, RequestInit, Response, ResponseBody, Result, ScheduleContext,
    ScheduledEvent, SendEmailBuilder,
};

/// The one transport of every fetch here (ARCH27 K7-9): the exchange, its body included, is
/// aborted after [`watcher::FETCH_SECS`], and an answer past [`watcher::MAX_REPLY_BYTES`] is
/// refused (by its declared length before it is read, else once it passes it). A Turso call, a
/// webhook, a probe, the ping or crt.sh that hangs or streams without end never holds the run.
async fn exchange(req: Request) -> std::result::Result<(u16, Vec<u8>), String> {
    let abort = AbortController::default();
    let signal = abort.signal();
    let work = async move {
        let mut resp = Fetch::Request(req)
            .send_with_signal(&signal)
            .await
            .map_err(|e| e.to_string())?;
        let status = resp.status_code();
        let cap = watcher::MAX_REPLY_BYTES.to_usize();
        let declared = resp.headers().get("content-length").ok().flatten();
        if watcher::declared_over(declared.as_deref(), cap) {
            return Err(format!("an answer longer than {cap} bytes"));
        }
        let body = match resp.body() {
            ResponseBody::Empty => Vec::new(),
            ResponseBody::Body(b) if b.len() > cap => {
                return Err(format!("an answer longer than {cap} bytes"))
            }
            ResponseBody::Body(b) => b.clone(),
            ResponseBody::Stream(_) => {
                let stream = resp.stream().map_err(|e| e.to_string())?;
                watcher::read_capped(&mut Pieces(stream), cap).await?
            }
        };
        Ok((status, body))
    };
    let limit = watcher::FETCH_SECS.to_duration();
    match watcher::before(work, Delay::from(limit)).await {
        Some(r) => r,
        None => {
            abort.abort();
            Err(format!("no answer within {} s", limit.as_secs()))
        }
    }
}

/// A fetch's body as [`watcher::BodyPieces`].
struct Pieces(worker::ByteStream);

impl watcher::BodyPieces for Pieces {
    async fn next_piece(&mut self) -> Option<std::result::Result<Vec<u8>, String>> {
        use futures_util::StreamExt;
        self.0.next().await.map(|r| r.map_err(|e| e.to_string()))
    }
}

struct WorkerHttp;

impl HttpPost for WorkerHttp {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = std::result::Result<(u16, Vec<u8>), String>> + 'a>> {
        Box::pin(async move {
            let headers = Headers::new();
            headers
                .set("content-type", "application/json")
                .map_err(|e| e.to_string())?;
            if let Some(b) = bearer {
                headers
                    .set("authorization", &format!("Bearer {b}"))
                    .map_err(|e| e.to_string())?;
            }
            let mut init = RequestInit::new();
            init.with_method(Method::Post)
                .with_headers(headers)
                .with_body(Some(js_sys::Uint8Array::from(&body[..]).into()));
            let req = Request::new_with_init(url, &init).map_err(|e| e.to_string())?;
            exchange(req).await
        })
    }
}

/// A non-empty secret.
fn secret(env: &Env, name: &str) -> Option<String> {
    env.secret(name)
        .ok()
        .map(|s| s.to_string().trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A plain setting of `[vars]` (`DOWN_SECS`).
fn setting(env: &Env, name: &str) -> Option<String> {
    env.var(name).ok().map(|v| v.to_string())
}

fn db(env: &Env) -> std::result::Result<Client<WorkerHttp>, String> {
    let url = secret(env, "CONTROL_URL").ok_or("the CONTROL_URL secret is missing")?;
    Ok(Client::new(WorkerHttp, &url, secret(env, "CONTROL_TOKEN")))
}

fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

/// POSTs `body` to `url`: whether a 2xx came back. A failure is logged without the URL.
async fn post(what: &str, url: &str, body: &serde_json::Value) -> bool {
    let bytes = serde_json::to_vec(body).unwrap_or_default();
    match WorkerHttp.post_json(url, None, bytes).await {
        Ok((status, _)) if (200..300).contains(&status) => true,
        Ok((status, _)) => {
            console_error!(
                "watcher: {what} answered HTTP {status}; the notice is tried again next run"
            );
            false
        }
        Err(_) => {
            console_error!("watcher: {what} did not answer; the notice is tried again next run");
            false
        }
    }
}

/// Where this Worker sends notices.
struct Channels {
    /// `DISCORD_WEBHOOK`: its path is its token.
    discord: Option<azlin_proto::Secret<String>>,
    /// `ALERT_WEBHOOK`: a plain JSON webhook (its URL is its credential).
    webhook: Option<azlin_proto::Secret<String>>,
    /// `ALERT_MAIL_FROM` and `ALERT_MAIL_TO`, sent through the `ALERT_MAIL` binding.
    mail: Option<(String, String)>,
    /// `ALERT_SECOND`: when the webhook and the mail get a notice.
    second: SecondMode,
}

impl Channels {
    fn of(env: &Env) -> Channels {
        let mail = match (secret(env, "ALERT_MAIL_FROM"), secret(env, "ALERT_MAIL_TO")) {
            (Some(from), Some(to)) => Some((from, to)),
            _ => None,
        };
        Channels {
            discord: secret(env, "DISCORD_WEBHOOK").map(azlin_proto::Secret::new),
            webhook: secret(env, "ALERT_WEBHOOK").map(azlin_proto::Secret::new),
            mail,
            second: SecondMode::parse(secret(env, "ALERT_SECOND").as_deref()),
        }
    }

    fn is_empty(&self) -> bool {
        self.discord.is_none() && self.webhook.is_none() && self.mail.is_none()
    }

    /// Sends `n`; whether any channel took it.
    async fn send(&self, env: &Env, n: &Notice) -> bool {
        let discord = match &self.discord {
            Some(url) => Some(post("discord", url.expose(), &alerts::discord_body(n)).await),
            None => None,
        };
        let mut took = discord == Some(true);
        if !self.second.wants(discord) {
            return took;
        }
        if let Some(url) = &self.webhook {
            took |= post("the alert webhook", url.expose(), &alerts::webhook_body(n)).await;
        }
        if let Some((from, to)) = &self.mail {
            took |= send_mail(env, from, to, n).await;
        }
        took
    }
}

/// `n` as an e-mail through Cloudflare's `send_email` binding (Email Routing; the address must be
/// verified there).
async fn send_mail(env: &Env, from: &str, to: &str, n: &Notice) -> bool {
    let Ok(mail) = env.send_email("ALERT_MAIL") else {
        console_error!("watcher: ALERT_MAIL_TO is set but wrangler.toml has no [[send_email]] ALERT_MAIL binding");
        return false;
    };
    let (subject, body) = alerts::mail(n);
    let message = SendEmailBuilder::builder(from, to, &subject)
        .text(&body)
        .build();
    match mail.send_with_builder(&message).await {
        Ok(_) => true,
        Err(_) => {
            console_error!(
                "watcher: the alert e-mail was refused; the notice is tried again next run"
            );
            false
        }
    }
}

/// Whether `url` answers a GET with a 2xx within [`watcher::FETCH_SECS`] (M40).
async fn answers(url: &str) -> bool {
    let Ok(req) = Request::new(url, Method::Get) else {
        return false;
    };
    matches!(exchange(req).await, Ok((status, _)) if (200..300).contains(&status))
}

/// Each block's address and the token server's, asked from Cloudflare's network (ENTERPRISE27
/// M40): `GET <endpoint>/health`, `GET <TOKEN_URL>/v1/tiers`. One that did not answer in two runs
/// in a row pages. A failed read of the blocks probes no block; no TOKEN_URL, no token server.
async fn probes(env: &Env, db: &Client<WorkerHttp>) -> watcher::Probes {
    let mut out = watcher::Probes::default();
    match watcher::probe_targets(db).await {
        Ok(targets) => {
            for (id, endpoint) in targets {
                let ok = answers(&watcher::probe_url(&endpoint)).await;
                if !ok {
                    console_error!("watcher: block {id}'s address did not answer its /health");
                }
                out.blocks.push((id, ok));
            }
        }
        Err(e) => console_error!("watcher: the blocks to probe did not read: {e}"),
    }
    if let Some(url) = setting(env, "TOKEN_URL").filter(|u| !u.trim().is_empty()) {
        let ok = answers(&watcher::token_probe_url(&url)).await;
        if !ok {
            console_error!("watcher: the token server did not answer at its address");
        }
        out.token_server = Some(ok);
    }
    out
}

/// One run: the rules, the notices, what went out. `Ok(true)` when every due notice went out and
/// every rule could look.
async fn run(env: &Env) -> std::result::Result<bool, String> {
    let db = db(env)?;
    let down_secs = setting(env, "DOWN_SECS")
        .and_then(|v| v.parse::<u64>().ok())
        .map(azlin_proto::units::Secs::new);
    let probed = probes(env, &db).await;
    let out = watcher::run_once_probed(&db, now(), down_secs, &probed)
        .await
        .map_err(|e| format!("run: {e}"))?;
    // a blind problem makes the ping `/fail`, a note is only said ([`watcher::Outcome::healthy`])
    for p in &out.problems {
        console_error!("watcher: {}: {p}", p.kind);
    }
    let channels = Channels::of(env);
    if channels.is_empty() && !out.notices.is_empty() {
        console_error!(
            "watcher: no alert channel is set (DISCORD_WEBHOOK, ALERT_WEBHOOK, ALERT_MAIL_TO): {} notice(s) wait",
            out.notices.len()
        );
    }
    let mut sent = Vec::new();
    if !channels.is_empty() {
        for n in &out.notices {
            if channels.send(env, n).await {
                sent.push(n.clone());
            }
        }
    }
    console_log!(
        "watcher: {} opened, {} resolved, {} of {} notice(s) sent, {} held",
        out.opened.len(),
        out.resolved.len(),
        sent.len(),
        out.notices.len(),
        out.held
    );
    // a notice that went out but is not marked goes out once more next run: told twice beats
    // not told
    watcher::mark_sent(&db, &sent, now())
        .await
        .map_err(|e| format!("marking what was sent: {e}"))?;
    Ok(out.healthy(sent.len()))
}

/// The dead-man switch: healthchecks.io notifies through its own channels when the pings stop
/// (the cron, the Worker or Turso is gone) or a run reports `/fail` (no channel took a notice, or
/// a rule was blind: a table it reads is missing). `/fail` means the watcher is blind; a node that
/// is down is a page, never a `/fail` (X-DELTA-NODE6-1).
async fn ping(env: &Env, ok: bool) {
    let Some(url) = secret(env, "HEALTHCHECKS_PING") else {
        return;
    };
    let url = if ok {
        url
    } else {
        format!("{}/fail", url.trim_end_matches('/'))
    };
    let sent = match Request::new(&url, Method::Get) {
        Ok(req) => exchange(req).await.map(|_| ()),
        Err(e) => Err(e.to_string()),
    };
    if sent.is_err() {
        console_error!("watcher: the healthchecks.io ping did not go out");
    }
}

/// The daily CT check (`azlin_proto::ct`): crt.sh's unexpired certificates for each of our
/// domains into `ct_certs`, ours and the ones logged before the first look marked known. An
/// unknown one pages `cert-unknown` through the rules on the next run (the check runs after the
/// rules and the ping, under a deadline). A failure or a timeout leaves `last_run` alone, so a
/// later run tries again; it is logged, and the pings stay as the rules decide.
async fn ct_check(env: &Env) -> std::result::Result<(), String> {
    use azlin_proto::ct;
    let db = db(env)?;
    let now = now();
    let Some(baseline) = ct::due(&db, now)
        .await
        .map_err(|e| format!("ct_state: {e}"))?
    else {
        return Ok(());
    };
    let domains = ct::domains(&db)
        .await
        .map_err(|e| format!("tls_domains: {e}"))?;
    let ours = ct::our_serials(&db)
        .await
        .map_err(|e| format!("our certificates: {e}"))?;
    let mut entries = Vec::new();
    for d in &domains {
        let url = ct::crtsh_url(d);
        let headers = Headers::new();
        headers
            .set("user-agent", "azlin-watcher (+https://azlin.io)")
            .map_err(|e| e.to_string())?;
        let mut init = RequestInit::new();
        init.with_method(Method::Get).with_headers(headers);
        let req = Request::new_with_init(&url, &init).map_err(|e| e.to_string())?;
        let (status, body) = exchange(req)
            .await
            .map_err(|e| format!("crt.sh for {d}: {e}"))?;
        if status != 200 {
            return Err(format!("crt.sh for {d}: HTTP {status}"));
        }
        let v: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| format!("crt.sh for {d}: {e}"))?;
        // K5: an answer that does not read fails the check; no run is recorded for it
        entries.extend(ct::parse_crtsh(&v).map_err(|e| format!("crt.sh for {d}: {e}"))?);
    }
    ct::record(&db, &entries, &ours, baseline, now)
        .await
        .map_err(|e| format!("ct_certs: {e}"))?;
    console_log!(
        "watcher: CT check: {} certificate(s) for {} domain(s)",
        entries.len(),
        domains.len()
    );
    Ok(())
}

/// The rules and the ping first, then the CT check under its deadline
/// (`watcher::scheduled_run`): crt.sh hanging never holds a page or the dead-man ping (K7-9).
#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    console_error_panic_hook::set_once();
    let rules = async {
        match run(&env).await {
            Ok(all_sent) => all_sent,
            Err(e) => {
                console_error!("watcher: {e}");
                false
            }
        }
    };
    let deadline = Delay::from(std::time::Duration::from_secs(watcher::CT_DEADLINE_SECS.get()));
    let ct = watcher::scheduled_run(rules, |ok| ping(&env, ok), ct_check(&env), deadline).await;
    match ct {
        Some(Ok(())) => {}
        Some(Err(e)) => console_error!("watcher: CT check: {e}"),
        None => console_error!(
            "watcher: CT check: no answer within {} s; tried again on the next run",
            watcher::CT_DEADLINE_SECS.get()
        ),
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    let path = req.path();
    if path != "/status.json" && path != "/" {
        return Response::error("not found", 404);
    }
    // ENTERPRISE27 n14: the edge's cache answers for a minute, so a crowd on the status page
    // reads Turso once a minute per location, not once per hit (a Worker's own answer is not
    // cached by its cache-control alone)
    let cache = worker::Cache::default();
    let key = watcher::status_cache_key(req.url()?.as_str());
    if let Ok(Some(hit)) = cache.get(key.as_str(), false).await {
        return Ok(hit);
    }
    let db = db(&env).map_err(worker::Error::RustError)?;
    let down_secs = setting(&env, "DOWN_SECS")
        .and_then(|v| v.parse::<u64>().ok())
        .map(azlin_proto::units::Secs::new)
        .unwrap_or(azlin_proto::paging::HEARTBEAT_DOWN_SECS);
    // the page lists a server that is still joining; no verdict of it counts one (X-AR6-f69c344c-4)
    let health = watcher::status_health(
        &db,
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(now()),
    )
    .await
    .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let status = watcher::status_json(&health, now(), down_secs);
    let h = Headers::new();
    h.set("content-type", "application/json")?;
    h.set("cache-control", "public, max-age=60")?;
    h.set("access-control-allow-origin", "*")?;
    let mut answer = Response::from_json(&status)?.with_headers(h);
    // a failed put only means the next hit reads Turso again
    if let Ok(copy) = answer.cloned() {
        let _ = cache.put(key.as_str(), copy).await;
    }
    Ok(answer)
}
