//! The local stack's mock host (`azctl mock-host`): the test stand-ins nothing stops or restarts on
//! its own, in one process, each on a thread of its own with its own runtime, so a slow one (the
//! WebDAV stand-in waiting out an injected latency) never holds up another:
//!
//! - the off-site WebDAV stand-in the stage-0 node copies to ([`crate::davmock`]);
//! - the watcher's test webhook: the outside services the watcher Worker calls land on this
//!   computer, a Discord webhook (`POST /discord/...`, answered 204 as Discord answers without
//!   `?wait`), the plain webhook of the second channel (`POST /hook/...`) and a healthchecks.io ping
//!   (`GET` or `POST /ping/...`, `/fail` too); every call a JSON line in its log, `GET /_received`
//!   returns them and `DELETE /_received` forgets them;
//! - the watcher's tick: Cloudflare runs the watcher's cron trigger every five minutes, `wrangler
//!   dev` only when asked (`--test-scheduled`), so the tick asks, once the watcher answers and
//!   then at its pace. Without it the local stack's alerts are never evaluated.
//!
//! What a chaos test kills or a command restarts on its own stays a process of its own: the
//! storage servers, the databases, the token server, the payment sandbox (`dev restart sandbox`),
//! the local CA (`dev stack restart local-ca`), the load balancer, the fault proxy, the relay and
//! the Workers.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

/// The longest call the test webhook reads.
const MAX_BODY: usize = 1024 * 1024;

/// How long the tick waits between its tries until the watcher first answers.
pub const FIRST_TICK_RETRY: Duration = Duration::from_secs(5);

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
                    log::warn!("the test webhook: {}: {e}", self.log.display());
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
            log::warn!("the test webhook: {}: {e}", self.log.display());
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

/// Serves the test webhook on `listen` until the process ends.
async fn serve_hooks(listen: String, hooks: Arc<Hooks>) -> anyhow::Result<()> {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::body::Incoming;
    use hyper::{Request, Response};

    crate::this_computer_only("the test webhook", &listen)?;
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| anyhow::anyhow!("the test webhook: {listen}: {e}"))?;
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
                log::debug!("the test webhook: {e}");
            }
        });
    }
}

/// How long the tick waits before its next run: a few seconds until the watcher first answered
/// (a Worker builds for minutes), then its pace.
pub fn tick_pause(answered: bool, every: Duration) -> Duration {
    if answered {
        every
    } else {
        FIRST_TICK_RETRY
    }
}

/// Asks `url` until the process ends: every few seconds until it first answers, then every
/// `every`; a failed run is said and the next one comes as planned.
async fn run_tick(url: String, every: Duration) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?;
    let mut answered = false;
    loop {
        let now = azlin_proto::time::rfc3339(azinit::util::now());
        match client.get(&url).send().await {
            Ok(r) if r.status().is_success() => {
                answered = true;
                log::info!("{now} the watcher's scheduled run ran");
            }
            Ok(r) => log::warn!("{now} the watcher's scheduled run answered {}", r.status()),
            Err(e) if answered => log::warn!("{now} the watcher's scheduled run failed: {e}"),
            // the watcher does not answer yet (it builds on its first start)
            Err(_) => {}
        }
        tokio::time::sleep(tick_pause(answered, every)).await;
    }
}

/// The WebDAV stand-in of a host: its port, its admin port, where it keeps the files, its user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavPlan {
    pub listen: String,
    pub admin: String,
    pub root: PathBuf,
    /// `user:password` every WebDAV request must bring; none: anyone.
    pub user: Option<String>,
}

/// What a mock host runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostPlan {
    pub dav: Option<DavPlan>,
    /// The test webhook: its address and its log.
    pub hook: Option<(String, PathBuf)>,
    /// The tick: the watcher's scheduled address and the pace.
    pub tick: Option<(String, Duration)>,
}

/// The plan `azctl mock-host`'s flags make: `--dav-listen ADDR --dav-admin ADDR --dav-root DIR
/// [--dav-user USER:PASSWORD]`, `--hook-listen ADDR --hook-log FILE`, `--tick-url URL
/// [--tick-every SECS]` (300 by default).
///
/// # Errors
/// An unknown flag, a flag without its value, a stand-in without what it needs, nothing to run.
pub fn host_args(args: &[String]) -> anyhow::Result<HostPlan> {
    let mut v: std::collections::BTreeMap<&str, String> = std::collections::BTreeMap::new();
    let mut i = 0;
    while let Some(flag) = args.get(i) {
        let value = args
            .get(i + 1)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("mock-host: {flag} needs a value"))?;
        let key = match flag.as_str() {
            "--dav-listen" => "dav-listen",
            "--dav-admin" => "dav-admin",
            "--dav-root" => "dav-root",
            "--dav-user" => "dav-user",
            "--hook-listen" => "hook-listen",
            "--hook-log" => "hook-log",
            "--tick-url" => "tick-url",
            "--tick-every" => "tick-every",
            other => anyhow::bail!("mock-host: unknown argument {other}"),
        };
        v.insert(key, value);
        i += 2;
    }
    let mut plan = HostPlan::default();
    if v.contains_key("dav-listen") || v.contains_key("dav-admin") || v.contains_key("dav-root") {
        let need = |k: &str| {
            v.get(k)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("mock-host: the WebDAV stand-in needs --{k}"))
        };
        plan.dav = Some(DavPlan {
            listen: need("dav-listen")?,
            admin: need("dav-admin")?,
            root: PathBuf::from(need("dav-root")?),
            user: v.get("dav-user").cloned(),
        });
    }
    if let Some(listen) = v.get("hook-listen") {
        let log = v
            .get("hook-log")
            .ok_or_else(|| anyhow::anyhow!("mock-host: the test webhook needs --hook-log"))?;
        plan.hook = Some((listen.clone(), PathBuf::from(log)));
    }
    if let Some(url) = v.get("tick-url") {
        let every = match v.get("tick-every") {
            Some(s) => s.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| {
                anyhow::anyhow!("mock-host: --tick-every takes seconds above 0, not {s}")
            })?,
            None => 300,
        };
        plan.tick = Some((url.clone(), Duration::from_secs(every)));
    }
    anyhow::ensure!(
        plan.dav.is_some() || plan.hook.is_some() || plan.tick.is_some(),
        "mock-host: nothing to run (--dav-listen, --hook-listen, --tick-url)"
    );
    Ok(plan)
}

/// Runs `job` on a thread of its own with a runtime of its own.
fn on_thread<F>(name: &str, job: F) -> anyhow::Result<std::thread::JoinHandle<anyhow::Result<()>>>
where
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(job)
        })
        .map_err(|e| anyhow::anyhow!("mock-host: the {name} thread: {e}"))
}

/// `azctl mock-host ...`: the stand-ins of [`host_args`], each on its thread, until the process
/// ends; one that stops ends the host (its log says why), so the stack sees it down.
pub async fn host_main(args: Vec<String>) -> anyhow::Result<i32> {
    let plan = host_args(&args)?;
    azinit::util::logging::init(
        "[mock-host] ",
        azinit::util::logging::level_from_env(),
        true,
    );
    let mut threads = Vec::new();
    if let Some(d) = plan.dav {
        let dav = Arc::new(crate::davmock::Dav::new(&d.root, d.user.as_deref())?);
        threads.push(on_thread("webdav", async move {
            crate::davmock::serve(dav, &d.listen, &d.admin).await
        })?);
    }
    if let Some((listen, log)) = plan.hook {
        let hooks = Arc::new(Hooks::new(log));
        threads.push(on_thread("webhook", serve_hooks(listen, hooks))?);
    }
    if let Some((url, every)) = plan.tick {
        threads.push(on_thread("tick", run_tick(url, every))?);
    }
    // the stand-ins serve until the process ends: a thread that returns has failed
    for t in threads {
        match t.join() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                log::error!("{e:#}");
                return Ok(1);
            }
            Err(_) => return Ok(1),
        }
    }
    Ok(0)
}

#[cfg(test)]
#[path = "mocks_tests.rs"]
mod tests;
