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
    /// The server's Turso token. This and the other secrets below are [`Secret`]s (ARCH27 RF10).
    ///
    /// [`Secret`]: azlin_proto::Secret
    pub control_token: Option<azlin_proto::Secret<String>>,
    /// Every token-master generation the server holds (`--token-master`: a file or the value itself,
    /// `g1:<base64>,g0:<base64>` or one bare base64 key).
    pub token_masters: Vec<azlin_proto::master::MasterKey>,
    pub dev: bool,
    pub long_lived: bool,
    /// `--base-url`: the address clients reach this server at (`pay_url`, a drive's `account_url`).
    pub base_url: Option<String>,
    /// `--issuer-year`: the year of new issuer keys (the Worker's `ISSUER_YEAR`).
    pub issuer_year: Option<i64>,
    /// `--issuer-keys`: a file `azctl token keys --file` wrote (`{"<tier>/<year>": "<PEM>"}`, the
    /// Worker's `ISSUER_KEYS`). The server never makes an issuer key itself.
    pub issuer_keys: Option<std::path::PathBuf>,
    /// `--webhook-secret`: a file or the value itself, the payment provider's webhook secret
    /// (`token-webhook-secret`, the Worker's `WEBHOOK_SECRET`); without it every webhook is refused.
    pub webhook_secret: Option<azlin_proto::Secret<String>>,
    /// `--cash-key`: a file or the value itself, the activation codes' MAC key (`token-cash-key`,
    /// the Worker's `CASH_KEY`, CONTRACT cash v1).
    pub cash_key: Option<azlin_proto::Secret<String>>,
    /// `--cash-mail-to`: a file or the JSON itself, `{"name", "lines": [..]}`, the operator's postal
    /// address for cash by post (the Worker's `CASH_MAIL_TO`). Without both, no cash payments.
    pub cash_mail_to: Option<String>,
    /// `--map-key` (repeatable, or comma-separated): the operator's map key anchors, as node.toml's
    /// `[map] keys` (the Worker's `MAP_KEYS`). Only price ladders and maps that key signed count;
    /// a dev server trusts the first key `map_keys` lists.
    pub map_keys: Vec<String>,
    /// `--cluster`: the cluster whose signed map sizes the capacity gate (the Worker's `CLUSTER`).
    pub cluster: String,
    /// `--acme-account-key`: a file or the value, the ACME account key (base64 PKCS#8, the
    /// keychain's `<env>/acme-account`, the Worker's `ACME_ACCOUNT_KEY`). With the challenge zone
    /// below, the cron renews the nodes' certificates ([`renewer`]).
    pub acme_account_key: Option<azlin_proto::Secret<String>>,
    /// `--acme-directory`: the CA (default Let's Encrypt; the mock's in the local stack).
    pub acme_directory: Option<String>,
    /// `--challenge-api`: the DNS API the TXT records go through (default Cloudflare's).
    pub challenge_api: Option<String>,
    /// `--challenge-zone`, `--challenge-zone-id`: the zone the `_acme-challenge` CNAMEs point
    /// into (the Worker's `CHALLENGE_ZONE`, `CHALLENGE_ZONE_ID`).
    pub challenge_zone: Option<String>,
    pub challenge_zone_id: Option<String>,
    /// `--challenge-token`: a file or the value, a token with DNS edit on that zone only.
    pub challenge_token: Option<azlin_proto::Secret<String>>,
    /// `--acme-wait-secs`: the DNS wait and the poll interval of an order (default the cron's);
    /// the local stack's mock CA answers at once.
    pub acme_wait: Option<azlin_proto::units::Secs>,
    /// The payment providers' settings as the Worker's variables name them (`PROVIDERS`,
    /// `PROVIDER_<ID>_SECRET_KEY`, ...), from `--provider ID:MODE` and the `--provider-*
    /// ID=VALUE` switches ([`provider_keys`]); empty: the v1 checkout only. Every value is a
    /// [`azlin_proto::Secret`]: the map mixes the providers' secret keys with their public
    /// settings, so a print of it shows none (RF10).
    pub provider_env: std::collections::BTreeMap<String, azlin_proto::Secret<String>>,
    /// `--pay-base-url`: where the return pages and the fields pages are (default the server's
    /// own address, which serves the return pages; production: the pay site).
    pub pay_base_url: Option<String>,
}

fn parse(args: &[String]) -> anyhow::Result<Opts> {
    let mut o = Opts {
        listen: "127.0.0.1:8081".into(),
        state: "dev/state/token".into(),
        control_url: String::new(),
        control_token: None,
        token_masters: Vec::new(),
        dev: false,
        long_lived: false,
        base_url: None,
        issuer_year: None,
        issuer_keys: None,
        webhook_secret: None,
        cash_key: None,
        cash_mail_to: None,
        map_keys: Vec::new(),
        cluster: String::new(),
        acme_account_key: None,
        acme_directory: None,
        challenge_api: None,
        challenge_zone: None,
        challenge_zone_id: None,
        challenge_token: None,
        acme_wait: None,
        provider_env: std::collections::BTreeMap::new(),
        pay_base_url: None,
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
                        .unwrap_or(v)
                        .into(),
                );
                i += 1;
            }
            "--token-master" => {
                let v = next()?;
                let s = std::fs::read_to_string(&v)
                    .map(|s| s.trim().to_string())
                    .unwrap_or(v);
                o.token_masters = azlin_proto::master::MasterKey::parse_list(&s)
                    .map_err(|e| anyhow::anyhow!("--token-master: {e}"))?;
                master_set = true;
                i += 1;
            }
            "--base-url" => {
                o.base_url = Some(next()?);
                i += 1;
            }
            "--webhook-secret" => {
                let v = next()?;
                let s = std::fs::read_to_string(&v)
                    .map(|s| s.trim().to_string())
                    .unwrap_or(v);
                o.webhook_secret = Some(s).filter(|s| !s.is_empty()).map(Into::into);
                i += 1;
            }
            "--cash-key" => {
                o.cash_key = Some(file_or_value(&next()?))
                    .filter(|s| !s.is_empty())
                    .map(Into::into);
                i += 1;
            }
            "--cash-mail-to" => {
                o.cash_mail_to = Some(file_or_value(&next()?)).filter(|s| !s.is_empty());
                i += 1;
            }
            "--issuer-keys" => {
                o.issuer_keys = Some(std::path::PathBuf::from(next()?));
                i += 1;
            }
            "--issuer-year" => {
                let v = next()?;
                o.issuer_year = Some(
                    v.parse()
                        .map_err(|_| anyhow::anyhow!("--issuer-year: not a year: {v}"))?,
                );
                i += 1;
            }
            "--map-key" => {
                let v = file_or_value(&next()?);
                o.map_keys.extend(
                    v.split(',')
                        .map(|k| k.trim().to_string())
                        .filter(|k| !k.is_empty()),
                );
                i += 1;
            }
            "--cluster" => {
                o.cluster = next()?;
                i += 1;
            }
            "--acme-account-key" => {
                o.acme_account_key = Some(file_or_value(&next()?))
                    .filter(|s| !s.is_empty())
                    .map(Into::into);
                i += 1;
            }
            "--acme-directory" => {
                o.acme_directory = Some(next()?).filter(|s| !s.is_empty());
                i += 1;
            }
            "--challenge-api" => {
                o.challenge_api = Some(next()?).filter(|s| !s.is_empty());
                i += 1;
            }
            "--challenge-zone" => {
                o.challenge_zone = Some(next()?).filter(|s| !s.is_empty());
                i += 1;
            }
            "--challenge-zone-id" => {
                o.challenge_zone_id = Some(next()?).filter(|s| !s.is_empty());
                i += 1;
            }
            "--challenge-token" => {
                o.challenge_token = Some(file_or_value(&next()?))
                    .filter(|s| !s.is_empty())
                    .map(Into::into);
                i += 1;
            }
            "--acme-wait-secs" => {
                let v = next()?;
                o.acme_wait = Some(
                    v.parse()
                        .map(azlin_proto::units::Secs::new)
                        .map_err(|_| anyhow::anyhow!("--acme-wait-secs: not a number: {v}"))?,
                );
                i += 1;
            }
            "--provider" => {
                let v = next()?;
                let list = o
                    .provider_env
                    .entry("PROVIDERS".into())
                    .or_default()
                    .expose_mut();
                if !list.is_empty() {
                    list.push(',');
                }
                list.push_str(v.trim());
                i += 1;
            }
            flag @ ("--provider-secret"
            | "--provider-webhook-secret"
            | "--provider-public"
            | "--provider-api"
            | "--provider-fields-page"
            | "--provider-methods"
            | "--provider-login"
            | "--provider-trans-key"
            | "--provider-timeout"
            | "--provider-page-hosts"
            | "--provider-jws-key"
            | "--provider-jws-kid"
            | "--provider-notify-key"
            | "--provider-notify-fingerprint") => {
                let v = next()?;
                let (id, value) = v.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!("{flag}: ID=VALUE, e.g. fake-stripe=sk_test_sandbox")
                })?;
                let (what, secret) = match flag {
                    "--provider-secret" => ("SECRET_KEY", true),
                    "--provider-webhook-secret" => ("WEBHOOK_SECRET", true),
                    "--provider-public" => ("PUBLIC", false),
                    "--provider-api" => ("API", false),
                    // the methods switched on at the provider, a comma list (stripe=card,ideal,blik)
                    "--provider-methods" => ("METHODS", false),
                    // dLocal signs with its login and sends a second key with every request
                    "--provider-login" => ("LOGIN", false),
                    "--provider-trans-key" => ("TRANS_KEY", true),
                    // seconds one call to the provider may take (default 20)
                    "--provider-timeout" => ("TIMEOUT_SECS", false),
                    // the hosts of its live payment pages (pay.dlocal.com,*.ebanxpay.com)
                    "--provider-page-hosts" => ("PAGE_HOSTS", false),
                    // EBANX: our JWS key (a PKCS#8 file) and the id EBANX gave it, and the key
                    // its notifications are signed with (an SPKI file) with its fingerprint
                    "--provider-jws-key" => ("JWS_KEY", true),
                    "--provider-jws-kid" => ("JWS_KID", false),
                    "--provider-notify-key" => ("NOTIFY_KEY", true),
                    "--provider-notify-fingerprint" => ("NOTIFY_FINGERPRINT", false),
                    _ => ("FIELDS_PAGE", false),
                };
                // a secret may be a file, as the other secret switches take it
                let value = if secret {
                    file_or_value(value)
                } else {
                    value.trim().to_string()
                };
                let name = azlin_token::providers::env_name(id.trim());
                o.provider_env.insert(
                    format!("PROVIDER_{name}_{what}"),
                    azlin_proto::Secret::new(value),
                );
                i += 1;
            }
            "--provider-test-clocks" => {
                let name = azlin_token::providers::env_name(next()?.trim());
                o.provider_env.insert(
                    format!("PROVIDER_{name}_TEST_CLOCKS"),
                    azlin_proto::Secret::new("1".to_string()),
                );
                i += 1;
            }
            "--pay-base-url" => {
                o.pay_base_url = Some(next()?).filter(|s| !s.trim().is_empty());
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

/// The payment providers of the switches, read the way the Worker reads its variables.
fn provider_keys(o: &Opts) -> anyhow::Result<Vec<azlin_token::providers::Secrets>> {
    azlin_token::providers::keys_from_env(&|k: &str| {
        o.provider_env.get(k).map(|v| v.expose().clone())
    })
    .map_err(|e| anyhow::anyhow!("payment providers: {e}"))
}

/// The providers this server offers, checked: a dev server (`--dev`) whose clients reach it at a
/// loopback address takes local stand-ins; no server takes a key in the wrong mode.
fn providers(
    o: &Opts,
    base_url: &str,
    dev: bool,
) -> anyhow::Result<azlin_token::providers::Providers> {
    let keys = provider_keys(o)?;
    let pay_base = o.pay_base_url.as_deref().unwrap_or(base_url);
    let dev_here = dev && azlin_token::dev_allowed(base_url);
    azlin_token::providers::Providers::build(keys, dev_here, pay_base)
        .map(|p| p.with_rsa(std::sync::Arc::new(crate::ctl::acme::NativeRsa)))
        .map_err(|e| anyhow::anyhow!("payment providers: {e}"))
}

/// A switch's value: the file it names (trimmed), else the value itself.
fn file_or_value(v: &str) -> String {
    std::fs::read_to_string(v)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| v.trim().to_string())
}

/// The renewal of the nodes' certificates (`azlin_token::renew`) from the switches: none when
/// none of them is given, an error when only some are (a server that silently renews nothing is
/// worse than one that does not start). `--acme-directory` and `--challenge-api` (stand-ins)
/// count on a dev server only (`dev_server`: `--dev` on a loopback address); elsewhere they are
/// refused (ENV27 leftover, [`azlin_token::renew::renewal_endpoints`]).
fn renewer(o: &Opts, dev_server: bool) -> anyhow::Result<Option<azlin_token::renew::Renewer>> {
    let parts = [
        (
            "--acme-account-key",
            o.acme_account_key.as_ref().map(|k| k.expose()),
        ),
        ("--challenge-zone", o.challenge_zone.as_ref()),
        ("--challenge-zone-id", o.challenge_zone_id.as_ref()),
        (
            "--challenge-token",
            o.challenge_token.as_ref().map(|t| t.expose()),
        ),
    ];
    let missing: Vec<&str> = parts
        .iter()
        .filter(|(_, v)| v.is_none())
        .map(|(n, _)| *n)
        .collect();
    if missing.len() == parts.len() {
        return Ok(None);
    }
    anyhow::ensure!(
        missing.is_empty(),
        "the certificate renewal needs {} too",
        missing.join(", ")
    );
    let account = o.acme_account_key.as_ref().map(|k| k.expose().as_str());
    let pkcs8 = azlin_proto::b64_decode(account.unwrap_or(""))
        .ok_or_else(|| anyhow::anyhow!("--acme-account-key: not base64 PKCS#8"))?;
    let key = crate::ctl::acme::AccountKey::from_pkcs8(&pkcs8)?;
    let (directory, dns_api) = azlin_token::renew::renewal_endpoints(
        o.acme_directory.as_deref(),
        o.challenge_api.as_deref(),
        dev_server,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Some(azlin_token::renew::Renewer {
        http: Box::new(crate::ctl::acme::LiveHttp(
            crate::ctl::testing::http_client(),
        )),
        key: Box::new(key),
        directory,
        dns_api,
        zone_id: o.challenge_zone_id.clone().unwrap_or_default(),
        zone_name: o.challenge_zone.clone().unwrap_or_default(),
        zone_token: o.challenge_token.clone().unwrap_or_default(),
        timing: match o.acme_wait {
            Some(wait) => azlin_proto::acme::order::Timing {
                dns_wait: wait.to_i64(),
                poll: wait.to_i64(),
                ..azlin_proto::acme::order::Timing::CRON
            },
            None => azlin_proto::acme::order::Timing::CRON,
        },
    }))
}

/// The public base URL the server writes into `pay_url` and a drive's `account_url`: `--base-url`,
/// else the one `token.json` keeps, else where the server listens. No trailing slash.
fn base_url(flag: Option<&str>, saved: &str, listen: &str) -> String {
    let pick = |v: &str| Some(v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty());
    flag.and_then(pick)
        .or_else(|| pick(saved))
        .unwrap_or_else(|| format!("http://{}", listen.trim()))
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    if args.first().map(String::as_str) == Some("keys") {
        return keys(&args[1..]);
    }
    let o = parse(&args)?;
    azinit::util::logging::init("[token] ", azinit::util::logging::level_from_env(), true);
    std::fs::create_dir_all(&o.state)?;
    let db = azinit::util::http::control_client(
        &o.control_url,
        o.control_token.as_ref().map(|t| t.expose_owned()),
    );
    let mut config =
        azlin_token::Config::load_or_create(&o.state, &o.token_masters, o.dev, o.long_lived)
            .map_err(|e| anyhow::anyhow!("token config: {e}"))?;
    config.base_url = base_url(o.base_url.as_deref(), &config.base_url, &o.listen);
    // --dev with a public --base-url is a misconfigured server: it does not start (ARCH27 K10)
    if let Some(m) = azlin_token::dev_refusal(o.dev || config.dev, &config.base_url) {
        anyhow::bail!(m);
    }
    if let Some(year) = o.issuer_year {
        config.year = year;
    }
    if let Some(file) = &o.issuer_keys {
        // serde's message without the values it quotes: the private keys (ARCH27 RF10)
        let keys: std::collections::BTreeMap<String, azlin_proto::Secret<String>> =
            serde_json::from_slice(
                &std::fs::read(file)
                    .map_err(|e| anyhow::anyhow!("--issuer-keys {}: {e}", file.display()))?,
            )
            .map_err(|e| {
                anyhow::anyhow!(
                    "--issuer-keys {}: {}",
                    file.display(),
                    azlin_proto::scrub::serde_message(&e.to_string())
                )
            })?;
        config.issuer_keys.extend(keys);
    }
    config.webhook_secret = o.webhook_secret.clone();
    if config.webhook_secret.is_none() {
        log::warn!("no --webhook-secret: every payment provider webhook is refused");
    }
    config.cash = azlin_token::cash::CashConfig::from_parts(
        o.cash_key.as_ref().map(|k| k.expose_owned()),
        o.cash_mail_to.as_deref(),
    )
    .map_err(|e| anyhow::anyhow!("--cash-mail-to: {e}"))?;
    if config.cash.is_none() {
        log::info!("no --cash-key and --cash-mail-to: no cash payments");
    }
    config
        .save()
        .map_err(|e| anyhow::anyhow!("token config: {e}"))?;
    let prices = azlin_token::PriceConfig {
        map_keys: o.map_keys.clone(),
        cluster: o.cluster.clone(),
    };
    if prices.map_keys.is_empty() && !o.dev {
        log::warn!("no --map-key: no price ladder counts, nothing is sold");
    }
    let dev_server = o.dev && azlin_token::dev_allowed(&config.base_url);
    let renewal = renewer(&o, dev_server)?;
    if renewal.is_none() {
        log::info!("no --acme-account-key and challenge zone: the nodes' certificates are not renewed here");
    }
    let payment = providers(&o, &config.base_url, o.dev)?;
    if payment.is_empty() {
        log::info!("no --provider: the checkout has the v1 page only");
    } else {
        log::info!("payment providers: {payment:?}");
    }
    // the same transport the certificate renewal uses: reqwest, its answers bounded
    let provider_http: Box<dyn azlin_token::providers::Http> = Box::new(
        crate::ctl::acme::LiveHttp(crate::ctl::testing::http_client()),
    );
    let service = Arc::new(
        Service::new(db, config)
            .with_prices(prices)
            .with_renewer(renewal)
            .with_providers(payment, Some(provider_http)),
    );
    service
        .ensure_schema()
        .await
        .map_err(|e| anyhow::anyhow!("token schema: {e}"))?;
    let listener = tokio::net::TcpListener::bind(&o.listen).await?;
    log::info!(
        "token server on {} (dev={}, long-lived={})",
        o.listen,
        service.config().dev,
        o.long_lived
    );
    let svc_bg = service.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            svc_bg
                .tick(
                    azinit::util::now(),
                    &azlin_token::SchedulerToken::scheduler(),
                )
                .await;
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
                    // bounded while it is read (RCONTROL17 RC8)
                    let limited = http_body_util::Limited::new(
                        req.into_body(),
                        azlin_token::MAX_BODY_BYTES.to_usize(),
                    );
                    let resp = match limited.collect().await {
                        Ok(b) => {
                            let request = TokRequest {
                                method,
                                path,
                                query,
                                headers,
                                body: b.to_bytes().to_vec(),
                                client_ip: Some(peer.ip().to_string()),
                            };
                            service.handle(request, azinit::util::now()).await
                        }
                        Err(e) if e.is::<http_body_util::LengthLimitError>() => {
                            let why = "the request body is too large";
                            azlin_token::Response::error(413, "body_too_large", why)
                        }
                        Err(e) => {
                            let why = format!("the request body could not be read: {e}");
                            azlin_token::Response::error(400, "bad_request", why)
                        }
                    };
                    let mut b = Response::builder().status(resp.status);
                    for (k, v) in &resp.headers {
                        b = b.header(k, v);
                    }
                    let answer = b
                        .body(Full::new(Bytes::from(resp.body)))
                        .unwrap_or_else(|e| {
                            log::error!("token server: an answer could not be built: {e}");
                            let mut r =
                                Response::new(Full::new(Bytes::from_static(b"internal error")));
                            *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
                            r
                        });
                    Ok::<_, std::convert::Infallible>(answer)
                }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await;
        });
    }
}

/// `azctl token keys [--file KEYS.json] [--year YYYY] [--json]`: the blind-RSA issuer keys of every
/// tier for the Worker's `ISSUER_KEYS` secret (`{"<tier>/<year>": "<PEM>"}`), printed as JSON. A Worker
/// cannot keep a key it generates (no disk, and every isolate would mint its own), so they are made
/// here: `--file` keeps them (created, or extended with the missing tiers and years), and the previous
/// years' keys stay in it for the tokens they signed. The year defaults to the current UTC year. With
/// `--json` (iso/docs/AZCTL-JSON.md) the document names the keys and which are new, never a private
/// key: those stay in the file.
/// Makes the issuer keys `tiers` lack for `year` in `file` (created, or extended; the earlier
/// keys stay for the tokens they signed). The keys, and the ids of the new ones.
pub fn ensure_keys_file(
    file: Option<&std::path::Path>,
    tiers: &[String],
    year: i64,
) -> anyhow::Result<(std::collections::BTreeMap<String, String>, Vec<String>)> {
    let mut keys: std::collections::BTreeMap<String, String> = match file {
        Some(f) if f.exists() => serde_json::from_slice(&std::fs::read(f)?)?,
        _ => Default::default(),
    };
    let mut new = Vec::new();
    for tier in tiers {
        let id = format!("{tier}/{year}");
        if keys.contains_key(&id) {
            continue;
        }
        let issuer = azlin_token::blind::Issuer::generate().map_err(|e| anyhow::anyhow!("{e}"))?;
        keys.insert(
            id.clone(),
            issuer.to_pem().map_err(|e| anyhow::anyhow!("{e}"))?,
        );
        new.push(id);
    }
    if let Some(f) = file {
        if let Some(dir) = f.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(f, serde_json::to_string(&keys)?)?;
    }
    Ok((keys, new))
}

fn keys(args: &[String]) -> anyhow::Result<i32> {
    let mut file = None;
    let mut year = azlin_proto::time::civil_from_days(azinit::util::now().div_euclid(86_400)).0;
    let mut json = false;
    // every tier a ladder may name: this command reads no database
    let mut tiers = azlin_token::tiers::known_tier_ids();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--json" {
            json = true;
            i += 1;
            continue;
        }
        let value = args
            .get(i + 1)
            .ok_or_else(|| anyhow::anyhow!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--file" => file = Some(std::path::PathBuf::from(value?)),
            "--year" => year = value?.parse()?,
            "--tiers" => {
                tiers = value?
                    .split(',')
                    .filter_map(|t| azlin_token::tiers::quota_of(t).map(|(id, _)| id))
                    .collect()
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 2;
    }
    let (keys, new) = ensure_keys_file(file.as_deref(), &tiers, year)?;
    let text = serde_json::to_string(&keys)?;
    if json {
        let doc = keys_document(&keys, &new, file.as_deref(), year);
        outln!(
            "{}",
            crate::ctl::out::envelope(
                &doc,
                Some("token keys"),
                None,
                azlin_proto::units::UnixSecs::new(azinit::util::now()),
            )?
        );
    } else {
        outln!("{text}");
    }
    Ok(0)
}

/// The `--json` document of `token keys`: the key ids and which of them are new, never a key.
fn keys_document(
    keys: &std::collections::BTreeMap<String, String>,
    new: &[String],
    file: Option<&std::path::Path>,
    year: i64,
) -> serde_json::Value {
    serde_json::json!({
        "file": file.map(|f| f.display().to_string()),
        "year": year,
        "keys": keys
            .keys()
            .map(|id| serde_json::json!({"id": id, "new": new.contains(id)}))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two required switches, then `extra`.
    fn args(extra: &[&str]) -> Vec<String> {
        let mut v = vec![
            "--token-master".to_string(),
            azlin_proto::b64(&[7u8; 32]),
            "--control-url".to_string(),
            "libsql://127.0.0.1:8080?tls=0".to_string(),
        ];
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    }

    #[test]
    fn the_base_url_switch_names_the_address_clients_reach_the_server_at() {
        let o = parse(&args(&["--base-url", "http://127.0.0.1:8081/"])).expect("parses");
        assert_eq!(o.base_url.as_deref(), Some("http://127.0.0.1:8081/"));
        assert_eq!(
            base_url(o.base_url.as_deref(), "https://saved.example", &o.listen),
            "http://127.0.0.1:8081"
        );
    }

    #[test]
    fn without_a_base_url_the_server_is_reached_where_it_listens_unless_its_state_names_one() {
        let o = parse(&args(&["--listen", "127.0.0.1:18081"])).expect("parses");
        assert_eq!(base_url(None, "", &o.listen), "http://127.0.0.1:18081");
        assert_eq!(
            base_url(None, " https://token.example/ ", &o.listen),
            "https://token.example"
        );
    }

    #[test]
    fn the_token_master_switch_takes_every_generation() {
        let o = parse(&args(&[])).expect("parses");
        assert_eq!(o.token_masters.len(), 1, "a bare key is generation 0");
        assert_eq!(o.token_masters[0].gen, 0);
        let g1 = azlin_proto::master::MasterKey::new(1, [8; 32]);
        let both = format!("{},g0:{}", g1.entry(), azlin_proto::b64(&[7u8; 32]));
        let mut a = args(&[]);
        a[1] = both;
        let o = parse(&a).expect("parses");
        let gens: Vec<u32> = o.token_masters.iter().map(|k| k.gen).collect();
        assert_eq!(gens, vec![1, 0]);
    }

    #[test]
    fn the_webhook_secret_switch_takes_a_file_or_the_value() {
        let o = parse(&args(&[])).expect("parses");
        assert_eq!(
            o.webhook_secret, None,
            "none given: every webhook is refused"
        );
        let o = parse(&args(&["--webhook-secret", "whsec_value"])).expect("parses");
        let shown = |o: &Opts| o.webhook_secret.as_ref().map(|s| s.expose_owned());
        assert_eq!(shown(&o).as_deref(), Some("whsec_value"));
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("token-webhook-secret");
        std::fs::write(&f, "whsec_file\n").expect("write");
        let o = parse(&args(&["--webhook-secret", f.to_str().expect("utf-8")])).expect("parses");
        assert_eq!(shown(&o).as_deref(), Some("whsec_file"), "trimmed");
    }

    #[test]
    fn the_certificate_renewal_needs_the_account_key_and_the_challenge_zone() {
        let o = parse(&args(&[])).expect("parses");
        assert!(
            renewer(&o, true).expect("no error").is_none(),
            "nothing given: off"
        );
        let key = super::super::ctl::acme::AccountKey::generate().expect("key");
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("acme-account");
        std::fs::write(&f, azlin_proto::b64(key.pkcs8())).expect("write");
        let full = args(&[
            "--acme-account-key",
            f.to_str().expect("utf-8"),
            "--acme-directory",
            "http://127.0.0.1:8785/acme/directory",
            "--challenge-api",
            "http://127.0.0.1:8785/client/v4",
            "--challenge-zone",
            "acme.azlin.test",
            "--challenge-zone-id",
            "local",
            "--challenge-token",
            "zone-token",
        ]);
        let o = parse(&full).expect("parses");
        let r = renewer(&o, true).expect("no error").expect("on");
        assert_eq!(r.directory, "http://127.0.0.1:8785/acme/directory");
        assert_eq!(r.dns_api, "http://127.0.0.1:8785/client/v4");
        assert_eq!(
            (r.zone_name.as_str(), r.zone_id.as_str()),
            ("acme.azlin.test", "local")
        );
        assert_eq!(r.zone_token.expose(), "zone-token");
        assert_eq!(r.key.jwk(), azlin_proto::acme::Es256::jwk(&key));
        assert_eq!(
            r.timing,
            azlin_proto::acme::order::Timing::CRON,
            "the cron's patience unless told"
        );
        let mut quick = full.clone();
        quick.extend(["--acme-wait-secs".to_string(), "2".to_string()]);
        let r = renewer(&parse(&quick).expect("parses"), true)
            .expect("no error")
            .expect("on");
        assert_eq!(
            (r.timing.dns_wait, r.timing.poll),
            (2, 2),
            "the local stack's mock CA answers at once"
        );
        // a part missing is an error, not a server that silently renews nothing
        let partial = args(&["--acme-account-key", f.to_str().expect("utf-8")]);
        let err = renewer(&parse(&partial).expect("parses"), true)
            .err()
            .expect("refused");
        assert!(err.to_string().contains("--challenge-zone"), "{err}");
        // ENV27 leftover: the stand-in CA and DNS API count on a dev server only; elsewhere they
        // are refused, and Let's Encrypt with Cloudflare's API (the defaults) or LE's staging go
        let err = renewer(&o, false).err().expect("stand-ins refused");
        assert!(err.to_string().contains("ACME_DIRECTORY"), "{err}");
        let mut real = full.clone();
        for (flag, v) in [
            ("--acme-directory", azlin_proto::acme::LETS_ENCRYPT),
            ("--challenge-api", azlin_proto::acme::CLOUDFLARE_API),
        ] {
            let at = real.iter().position(|a| a == flag).expect("the switch");
            real[at + 1] = v.to_string();
        }
        let r = renewer(&parse(&real).expect("parses"), false)
            .expect("Let's Encrypt and Cloudflare anywhere")
            .expect("on");
        assert_eq!(r.directory, azlin_proto::acme::LETS_ENCRYPT);
    }

    /// ENV27 leftover: the renewal's CA and DNS API overrides worked in any environment, live
    /// included, so a changed variable sent the challenge zone's token wherever it pointed. A dev
    /// server takes stand-ins; elsewhere only Let's Encrypt (or its staging) and Cloudflare's API.
    #[test]
    fn env27_the_renewals_stand_ins_count_on_a_dev_server_only() {
        use azlin_token::renew::{renewal_endpoints, LETS_ENCRYPT_STAGING};
        let mock_ca = "http://127.0.0.1:8785/acme/directory";
        let mock_dns = "http://127.0.0.1:8785/client/v4";
        assert_eq!(
            renewal_endpoints(Some(mock_ca), Some(mock_dns), true),
            Ok((mock_ca.to_string(), mock_dns.to_string()))
        );
        let ca = renewal_endpoints(Some(mock_ca), None, false).unwrap_err();
        assert!(
            ca.contains("ACME_DIRECTORY") && ca.contains(mock_ca),
            "{ca}"
        );
        let dns =
            renewal_endpoints(None, Some("https://evil.example/client/v4"), false).unwrap_err();
        assert!(dns.contains("CHALLENGE_DNS_API"), "{dns}");
        assert_eq!(
            renewal_endpoints(None, Some(" "), false),
            Ok((
                azlin_proto::acme::LETS_ENCRYPT.to_string(),
                azlin_proto::acme::CLOUDFLARE_API.to_string()
            )),
            "none or empty: the defaults"
        );
        assert!(renewal_endpoints(Some(LETS_ENCRYPT_STAGING), None, false).is_ok());
    }

    #[test]
    fn the_provider_switches_become_the_providers_and_their_secrets() {
        let dir = tempfile::tempdir().expect("tmp");
        let hook = dir.path().join("stripe-webhook-secret");
        std::fs::write(&hook, "whsec_from_file\n").expect("write");
        let o = parse(&args(&[
            "--provider",
            "fake-stripe:test",
            "--provider",
            "fake-gocardless:test",
            "--provider-secret",
            "fake-stripe=sk_test_sandbox",
            "--provider-webhook-secret",
            &format!("fake-stripe={}", hook.display()),
            "--provider-public",
            "fake-stripe=pk_test_sandbox",
            "--provider-api",
            "fake-stripe=http://127.0.0.1:8784/stripe",
            "--provider-secret",
            "fake-gocardless=sandbox_token",
            "--provider-webhook-secret",
            "fake-gocardless=sandbox_webhook_secret",
            "--provider-api",
            "fake-gocardless=http://127.0.0.1:8784/gocardless",
            "--pay-base-url",
            "http://127.0.0.1:8081",
        ]))
        .expect("parses");
        let keys = provider_keys(&o).expect("the providers");
        let ids: Vec<&str> = keys.iter().map(|k| k.id.as_str()).collect();
        assert_eq!(ids, ["fake-stripe", "fake-gocardless"]);
        assert_eq!(
            keys[0]
                .webhook_secrets
                .iter()
                .map(|s| s.expose().as_str())
                .collect::<Vec<_>>(),
            vec!["whsec_from_file"],
            "a file's value, trimmed"
        );
        assert_eq!(
            keys[0].api_base.as_deref(),
            Some("http://127.0.0.1:8784/stripe")
        );
        assert_eq!(o.pay_base_url.as_deref(), Some("http://127.0.0.1:8081"));
        let dev =
            providers(&o, "http://127.0.0.1:8081", true).expect("a dev server takes the stand-ins");
        assert_eq!(dev.list.len(), 2);
        assert!(
            providers(&o, "http://127.0.0.1:8081", false).is_err(),
            "not without --dev"
        );
        assert!(
            providers(&o, "https://token-trial.azlin.io", true).is_err(),
            "never on a public address"
        );
        assert!(parse(&args(&["--provider-secret", "no-equals-sign"])).is_err());
        let none = parse(&args(&[])).expect("parses");
        assert!(
            provider_keys(&none).expect("none").is_empty(),
            "no provider: the v1 checkout only"
        );
        // SECRET27 leftover (RF10): the map of settings holds the secret keys too, and a print
        // of it shows none of them
        let shown = format!("{:?}", o.provider_env);
        for secret in ["sk_test_sandbox", "whsec_from_file", "sandbox_token"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(shown.contains("PROVIDER_FAKE_STRIPE_SECRET_KEY"), "{shown}");
        assert_eq!(
            o.provider_env.get("PROVIDERS").map(|p| p.expose().as_str()),
            Some("fake-stripe:test,fake-gocardless:test"),
            "the --provider list grows in place"
        );
    }

    #[test]
    fn the_issuer_year_switch_sets_the_year_of_new_issuer_keys() {
        let o = parse(&args(&["--issuer-year", "2027"])).expect("parses");
        assert_eq!(o.issuer_year, Some(2027));
        assert!(parse(&args(&["--issuer-year", "next"])).is_err());
    }

    #[test]
    fn the_keys_document_names_the_keys_and_never_holds_a_private_one() {
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("keys.json");
        let args: Vec<String> = [
            "--file",
            f.to_str().expect("utf-8"),
            "--year",
            "2031",
            "--json",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(keys(&args).expect("keys"), 0);
        let stored: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(&f).expect("file")).expect("JSON");
        assert!(
            stored.values().all(|pem| pem.contains("PRIVATE KEY")),
            "the file keeps the keys"
        );
        let new: Vec<String> = stored.keys().cloned().collect();
        let doc = keys_document(&stored, &new, Some(f.as_path()), 2031).to_string();
        assert!(!doc.contains("PRIVATE KEY"), "{doc}");
        assert!(
            doc.contains("/2031") && doc.contains("\"new\":true"),
            "{doc}"
        );
    }
}
