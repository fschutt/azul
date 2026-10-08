//! `azctl token`: the token server run natively for local tests (D54). The logic is `azlin-token`; this
//! file is the hyper server around it with the dev state on disk.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};

use azlin_token::{Request as TokRequest, Service};

pub struct Opts {
    pub listen: String,
    pub state: std::path::PathBuf,
    pub control_url: String,
    pub control_token: Option<String>,
    pub token_master: [u8; 32],
    pub dev: bool,
    pub long_lived: bool,
}

fn parse(args: &[String]) -> anyhow::Result<Opts> {
    let mut o = Opts {
        listen: "127.0.0.1:8081".into(),
        state: "dev/state/token".into(),
        control_url: String::new(),
        control_token: None,
        token_master: [0; 32],
        dev: false,
        long_lived: false,
    };
    let mut i = 0;
    let mut master_set = false;
    while i < args.len() {
        let next = || {
            args.get(i + 1)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("{} needs a value", args[i]))
        };
        match args[i].as_str() {
            "--listen" => {
                o.listen = next()?;
                i += 1;
            }
            "--state" => {
                o.state = next()?.into();
                i += 1;
            }
            "--control-url" => {
                o.control_url = next()?;
                i += 1;
            }
            "--control-token" => {
                let v = next()?;
                o.control_token = Some(
                    std::fs::read_to_string(&v)
                        .map(|s| s.trim().to_string())
                        .unwrap_or(v),
                );
                i += 1;
            }
            "--token-master" => {
                let v = next()?;
                let s = std::fs::read_to_string(&v)
                    .map(|s| s.trim().to_string())
                    .unwrap_or(v);
                o.token_master = azlin_proto::b64_decode(&s)
                    .and_then(|b| b.try_into().ok())
                    .ok_or_else(|| anyhow::anyhow!("token master must be 32 bytes base64"))?;
                master_set = true;
                i += 1;
            }
            "--dev" => o.dev = true,
            "--long-lived" => o.long_lived = true,
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 1;
    }
    anyhow::ensure!(master_set, "--token-master is required");
    anyhow::ensure!(!o.control_url.is_empty(), "--control-url is required");
    Ok(o)
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    if args.first().map(String::as_str) == Some("keys") {
        return keys(&args[1..]);
    }
    let o = parse(&args)?;
    azinit::util::logging::init("[token] ", azinit::util::logging::level_from_env(), true);
    std::fs::create_dir_all(&o.state)?;
    let db = azinit::util::http::control_client(&o.control_url, o.control_token.clone());
    let config = azlin_token::Config::load_or_create(&o.state, o.token_master, o.dev, o.long_lived)
        .map_err(|e| anyhow::anyhow!("token config: {e}"))?;
    let service = Arc::new(Service::new(db, config));
    service
        .ensure_schema()
        .await
        .map_err(|e| anyhow::anyhow!("token schema: {e}"))?;
    let listener = tokio::net::TcpListener::bind(&o.listen).await?;
    log::info!(
        "token server on {} (dev={}, long-lived={})",
        o.listen,
        o.dev,
        o.long_lived
    );
    let svc_bg = service.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            svc_bg.tick(azinit::util::now()).await;
        }
    });
    loop {
        let (stream, peer) = listener.accept().await?;
        let service = service.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let service = service.clone();
                async move {
                    let method = req.method().to_string();
                    let path = req.uri().path().to_string();
                    let query = req.uri().query().map(String::from);
                    let headers: Vec<(String, String)> = req
                        .headers()
                        .iter()
                        .filter_map(|(k, v)| {
                            v.to_str()
                                .ok()
                                .map(|v| (k.as_str().to_string(), v.to_string()))
                        })
                        .collect();
                    let body = req
                        .into_body()
                        .collect()
                        .await
                        .map(|b| b.to_bytes().to_vec())
                        .unwrap_or_default();
                    let resp = service
                        .handle(
                            TokRequest {
                                method,
                                path,
                                query,
                                headers,
                                body,
                                client_ip: Some(peer.ip().to_string()),
                            },
                            azinit::util::now(),
                        )
                        .await;
                    let mut b = Response::builder().status(resp.status);
                    for (k, v) in &resp.headers {
                        b = b.header(k, v);
                    }
                    Ok::<_, std::convert::Infallible>(
                        b.body(Full::new(Bytes::from(resp.body))).expect("response"),
                    )
                }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await;
        });
    }
}

/// `azctl token keys [--file KEYS.json] [--year YYYY]`: the blind-RSA issuer keys of every tier for the
/// Worker's `ISSUER_KEYS` secret (`{"<tier>/<year>": "<PEM>"}`), printed as JSON. A Worker cannot keep a
/// key it generates (no disk, and every isolate would mint its own), so they are made here: `--file`
/// keeps them (created, or extended with the missing tiers and years), and the previous years' keys stay
/// in it for the tokens they signed. The year defaults to the current UTC year.
fn keys(args: &[String]) -> anyhow::Result<i32> {
    let mut file = None;
    let mut year = azlin_proto::time::civil_from_days(azinit::util::now().div_euclid(86_400)).0;
    let mut i = 0;
    while i < args.len() {
        let value = args
            .get(i + 1)
            .ok_or_else(|| anyhow::anyhow!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--file" => file = Some(std::path::PathBuf::from(value?)),
            "--year" => year = value?.parse()?,
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 2;
    }
    let mut keys: std::collections::BTreeMap<String, String> = match &file {
        Some(f) if f.exists() => serde_json::from_slice(&std::fs::read(f)?)?,
        _ => Default::default(),
    };
    for tier in azlin_token::tiers::TIERS.iter() {
        let id = format!("{}/{year}", tier.id);
        if keys.contains_key(&id) {
            continue;
        }
        let issuer = azlin_token::blind::Issuer::generate().map_err(|e| anyhow::anyhow!("{e}"))?;
        keys.insert(id, issuer.to_pem().map_err(|e| anyhow::anyhow!("{e}"))?);
    }
    let json = serde_json::to_string(&keys)?;
    if let Some(f) = &file {
        if let Some(dir) = f.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(f, &json)?;
    }
    println!("{json}");
    Ok(0)
}
