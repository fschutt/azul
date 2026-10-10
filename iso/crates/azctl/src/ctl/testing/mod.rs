//! `azctl test ...` (§16.2): every suite is a list of named checks with evidence, printed as one screen,
//! and the exit code is non-zero on any failure. CI and the Mac run the same commands.

pub mod chaos;
pub mod cli;
pub mod cli_dev;
pub mod dev_helpers;
pub mod differential;
pub mod e2e;
pub mod fake_dns;
pub mod gui;
pub mod invariants;
pub mod kernel;
pub mod linearizability;
pub mod load;
pub mod overflow;
pub mod providers;
pub mod s3tests;
#[cfg(feature = "dev")]
pub mod sim;
pub mod warp;

use std::time::{Duration, Instant};

use azlin_proto::s3req::{S3Client, SignedRequest};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Suite {
    pub name: String,
    pub checks: Vec<Check>,
}

impl Suite {
    pub fn new(name: &str) -> Suite {
        Suite {
            name: name.into(),
            checks: vec![],
        }
    }

    pub fn add(&mut self, name: &str, started: Instant, r: Result<String, String>) {
        let ms = started.elapsed().as_millis() as u64;
        let (ok, detail) = match r {
            Ok(d) => (true, d),
            Err(e) => (false, e),
        };
        say!(
            "  {} {:<52} {:>6} ms  {}",
            if ok { "ok  " } else { "FAIL" },
            name,
            ms,
            truncate(&detail, 90)
        );
        self.checks.push(Check {
            name: name.into(),
            ok,
            detail,
            ms,
        });
    }

    pub async fn run<F, Fut>(&mut self, name: &str, f: F)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<String, String>>,
    {
        let started = Instant::now();
        let r = f().await;
        self.add(name, started, r);
    }

    pub fn failed(&self) -> usize {
        self.checks.iter().filter(|c| !c.ok).count()
    }
}

pub fn truncate(s: &str, n: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// One-screen summary and the exit code.
pub fn summary(suites: &[Suite]) -> i32 {
    say!();
    say!("{:<34} {:>6} {:>6}", "suite", "passed", "failed");
    let mut failed = 0;
    for s in suites {
        let f = s.failed();
        failed += f;
        say!(
            "{:<34} {:>6} {:>6}{}",
            s.name,
            s.checks.len() - f,
            f,
            if f > 0 { "  <--" } else { "" }
        );
    }
    say!();
    if failed == 0 {
        say!("result: ok ({} suites)", suites.len());
        0
    } else {
        say!("result: FAILED ({failed} checks)");
        for s in suites {
            for c in s.checks.iter().filter(|c| !c.ok) {
                say!("  {} / {}: {}", s.name, c.name, truncate(&c.detail, 600));
            }
        }
        1
    }
}

pub type Reply = (u16, Vec<(String, String)>, Vec<u8>);

/// Sends a signed request with reqwest.
pub async fn send(http: &reqwest::Client, r: SignedRequest) -> anyhow::Result<Reply> {
    let method = reqwest::Method::from_bytes(r.method.as_bytes())?;
    let mut req = http.request(method, &r.url);
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    if !r.body.is_empty() {
        req = req.body(r.body);
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = resp.bytes().await?.to_vec();
    Ok((status, headers, body))
}

pub fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .pool_max_idle_per_host(16)
        .build()
        .expect("client")
}

/// What a suite runs against.
#[derive(Clone)]
pub struct Target {
    pub endpoint: String,
    pub nodes: Vec<String>,
    pub bucket: String,
    pub client: S3Client,
    pub http: reqwest::Client,
    pub now: fn() -> i64,
    pub token_url: Option<String>,
}

impl Target {
    pub fn for_node(&self, url: &str) -> S3Client {
        let mut c = self.client.clone();
        c.endpoint = url.trim_end_matches('/').to_string();
        c
    }
}
