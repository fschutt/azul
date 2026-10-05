//! The watcher as a Cloudflare Worker (§7.8, D55): `azlin_proto::watcher` on a cron trigger, pages to
//! Discord, a ping to healthchecks.io, and `status.json` for the status page.

use std::future::Future;
use std::pin::Pin;

use azlin_proto::hrana::{Client, HttpPost};
use azlin_proto::watcher;
use worker::{
    event, Context, Env, Fetch, Headers, Method, Request, RequestInit, Response, Result,
    ScheduleContext, ScheduledEvent,
};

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
            let mut resp = Fetch::Request(req)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let status = resp.status_code();
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            Ok((status, bytes))
        })
    }
}

fn var(env: &Env, name: &str) -> Option<String> {
    env.secret(name)
        .ok()
        .map(|s| s.to_string())
        .or_else(|| env.var(name).ok().map(|v| v.to_string()))
}

fn db(env: &Env) -> Result<Client<WorkerHttp>> {
    let url = var(env, "CONTROL_URL")
        .ok_or_else(|| worker::Error::RustError("CONTROL_URL missing".into()))?;
    Ok(Client::new(WorkerHttp, &url, var(env, "CONTROL_TOKEN")))
}

fn now() -> i64 {
    (js_sys::Date::now() / 1000.0) as i64
}

async fn post_json(url: &str, body: &serde_json::Value) -> std::result::Result<u16, String> {
    let (status, _) = WorkerHttp
        .post_json(url, None, serde_json::to_vec(body).unwrap_or_default())
        .await?;
    Ok(status)
}

#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, _ctx: ScheduleContext) {
    console_error_panic_hook::set_once();
    let Ok(db) = db(&env) else { return };
    let down_secs = var(&env, "DOWN_SECS").and_then(|v| v.parse().ok());
    let Ok(out) = watcher::run_once(&db, now(), down_secs).await else {
        return;
    };
    let webhook = var(&env, "DISCORD_WEBHOOK");
    let mut delivered = Vec::new();
    if let Some(url) = &webhook {
        for (id, page) in &out.opened {
            if post_json(url, &watcher::discord_body(page, false))
                .await
                .is_ok()
            {
                delivered.push(*id);
            }
        }
        for (id, key) in &out.resolved {
            let body = serde_json::json!({"content": format!("✅ cleared: {key}"), "username": "azlin watcher"});
            if post_json(url, &body).await.is_ok() {
                delivered.push(*id);
            }
        }
    }
    let _ = watcher::mark_delivered(&db, &delivered).await;
    // the dead-man's switch: healthchecks.io pages through the same Discord channel when this stops
    if let Some(ping) = var(&env, "HEALTHCHECKS_PING") {
        if let Ok(req) = Request::new(&ping, Method::Get) {
            let _ = Fetch::Request(req).send().await;
        }
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    let path = req.path();
    if path != "/status.json" && path != "/" {
        return Response::error("not found", 404);
    }
    let db = db(&env)?;
    let down_secs = var(&env, "DOWN_SECS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(azlin_proto::paging::HEARTBEAT_DOWN_SECS);
    let health = watcher::health(&db, now())
        .await
        .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let status = watcher::status_json(&health, now(), down_secs);
    let h = Headers::new();
    h.set("content-type", "application/json")?;
    h.set("cache-control", "public, max-age=60")?;
    h.set("access-control-allow-origin", "*")?;
    Ok(Response::from_json(&status)?.with_headers(h))
}
