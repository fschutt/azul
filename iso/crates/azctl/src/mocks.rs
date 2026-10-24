//! Two helpers of the local stack's watcher, each a process of its own that the stack starts:
//!
//! - `azctl hook-mock --listen ADDR --log FILE`: the outside services the watcher Worker calls, so
//!   its notices land on this computer: a Discord webhook (`POST /discord/...`, answered 204 as
//!   Discord answers without `?wait`), the plain webhook of the second channel (`POST /hook/...`)
//!   and a healthchecks.io ping (`GET` or `POST /ping/...`, `/fail` too). Every call is a JSON
//!   line in FILE; `GET /_received` returns them, `DELETE /_received` forgets them.
//! - `azctl cron-tick --url URL --every SECS`: the watcher's cron trigger. Cloudflare runs it every five
//!   minutes; `wrangler dev` runs it only when asked (`--test-scheduled`), so the tick asks: at
//!   once, then every SECS. Without it the local stack's alerts are never evaluated.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

/// The longest call the test webhook reads.
const MAX_BODY: usize = 1024 * 1024;

/// The test webhook: where it keeps what it received.
pub struct Hooks {
    log: PathBuf,
    /// One writer at a time: two notices at once must not interleave their lines.
    lock: Mutex<()>,
}

impl Hooks {
    pub fn new(log: PathBuf) -> Hooks {
        Hooks {
            log,
            lock: Mutex::new(()),
        }
    }

    /// The answer to one call: its status, its content type and its body.
    pub fn handle(&self, method: &str, path: &str, body: &[u8]) -> (u16, &'static str, Vec<u8>) {
        const TEXT: &str = "text/plain";
        match method {
            "GET" if path == "/_received" => (200, "application/json", self.received()),
            "GET" if path.starts_with("/ping") => {
                self.record(method, path, b"");
                (200, TEXT, b"OK".to_vec())
            }
            "POST" if path.starts_with("/discord") => {
                self.record(method, path, body);
                (204, TEXT, Vec::new())
            }
            "POST" if path.starts_with("/hook") || path.starts_with("/ping") => {
                self.record(method, path, body);
                (200, TEXT, b"OK".to_vec())
            }
            "DELETE" if path == "/_received" => {
                let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
                if let Err(e) = std::fs::write(&self.log, b"") {
                    log::warn!("hook-mock: {}: {e}", self.log.display());
                }
                (204, TEXT, Vec::new())
            }
            _ => (404, TEXT, b"not found\n".to_vec()),
        }
    }

    /// Appends a call to the log: its body as JSON, or as text when it is no JSON.
    fn record(&self, method: &str, path: &str, body: &[u8]) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or_default();
        let mut entry = json!({ "at": at, "method": method, "path": path });
        if body.is_empty() {
            entry["json"] = Value::Null;
        } else {
            match serde_json::from_slice::<Value>(body) {
                Ok(v) => entry["json"] = v,
                Err(_) => entry["text"] = Value::String(String::from_utf8_lossy(body).into_owned()),
            }
        }
        let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let line = format!("{entry}\n");
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
        if let Err(e) = written {
            log::warn!("hook-mock: {}: {e}", self.log.display());
        }
    }

    /// Every call received so far, as a JSON array.
    fn received(&self) -> Vec<u8> {
        let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let entries: Vec<Value> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        Value::Array(entries).to_string().into_bytes()
    }
}

/// `azctl hook-mock --listen 127.0.0.1:8799 --log FILE`.
pub async fn hook_main(args: Vec<String>) -> anyhow::Result<i32> {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::body::Incoming;
    use hyper::{Request, Response};

    let mut listen: Option<String> = None;
    let mut log_file: Option<PathBuf> = None;
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        let value = args
            .get(i + 1)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("hook-mock: {flag} needs a value"))?;
        match flag.as_str() {
            "--listen" => listen = Some(value),
            "--log" => log_file = Some(value.into()),
            other => anyhow::bail!("hook-mock: unknown argument {other}"),
        }
        i += 2;
    }
    let listen = listen.ok_or_else(|| anyhow::anyhow!("hook-mock: --listen is needed"))?;
    let log_file = log_file.ok_or_else(|| anyhow::anyhow!("hook-mock: --log is needed"))?;
    azinit::util::logging::init("[hook-mock] ", azinit::util::logging::level_from_env(), true);
    let hooks = Arc::new(Hooks::new(log_file));
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| anyhow::anyhow!("hook-mock: {listen}: {e}"))?;
    log::info!("the watcher's test webhook on http://{listen}");
    loop {
        let (stream, _) = listener.accept().await?;
        let hooks = hooks.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let hooks = hooks.clone();
                async move {
                    let method = req.method().to_string();
                    let path = req
                        .uri()
                        .path_and_query()
                        .map(|p| p.as_str().to_string())
                        .unwrap_or_default();
                    let body = http_body_util::Limited::new(req.into_body(), MAX_BODY)
                        .collect()
                        .await
                        .map(|b| b.to_bytes().to_vec())
                        .unwrap_or_default();
                    let (status, kind, out) = hooks.handle(&method, &path, &body);
                    let answer = Response::builder()
                        .status(status)
                        .header(hyper::header::CONTENT_TYPE, kind)
                        .body(Full::new(Bytes::from(out)))
                        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
                    Ok::<_, std::convert::Infallible>(answer)
                }
            });
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await
            {
                log::debug!("hook-mock: {e}");
            }
        });
    }
}

/// The tick's address and pause.
///
/// # Errors
/// No address, a pause that is not a whole number of seconds above 0, an unknown flag.
pub fn tick_args(args: &[String]) -> anyhow::Result<(String, Duration)> {
    let mut url: Option<String> = None;
    let mut every: Option<u64> = None;
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        let value = args
            .get(i + 1)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("cron-tick: {flag} needs a value"))?;
        match flag.as_str() {
            "--url" => url = Some(value),
            "--every" => {
                every = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|s: &u64| *s > 0)
                        .ok_or_else(|| anyhow::anyhow!("cron-tick: --every takes seconds above 0, not {value}"))?,
                );
            }
            other => anyhow::bail!("cron-tick: unknown argument {other}"),
        }
        i += 2;
    }
    let url = url.ok_or_else(|| anyhow::anyhow!("cron-tick: --url is needed"))?;
    Ok((url, Duration::from_secs(every.unwrap_or(300))))
}

/// `azctl cron-tick --url URL --every SECS`: asks URL at once and then every SECS, for as long as the
/// process runs; a failed run is said and the next one comes as planned.
pub async fn tick_main(args: Vec<String>) -> anyhow::Result<i32> {
    let (url, every) = tick_args(&args)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    loop {
        match client.get(&url).send().await {
            Ok(r) if r.status().is_success() => outln!("{} the scheduled run ran", azlin_proto::time::rfc3339(azinit::util::now())),
            Ok(r) => errln!(
                "{} the scheduled run answered {}",
                azlin_proto::time::rfc3339(azinit::util::now()),
                r.status()
            ),
            Err(e) => errln!(
                "{} the scheduled run failed: {e}",
                azlin_proto::time::rfc3339(azinit::util::now())
            ),
        }
        tokio::time::sleep(every).await;
    }
}

#[cfg(test)]
#[path = "mocks_tests.rs"]
mod tests;
