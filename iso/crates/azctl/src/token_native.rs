//! `azctl token`: the token server run natively for local tests (D54). The logic is `azlin-token`; this
//! file is the hyper server around it with the dev state on disk.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};

use azinit::util::serve::{serve_conn, ConnLimits, Permits};
use azlin_token::{MapRoot, Request as TokRequest, Service};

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
    /// `--map-root`: the name of the operator's root key, as node.toml's `[map] root` (the Worker's `MAP_ROOT`). Only price
    /// ladders and maps count that a map key signed for which this key vouches; a dev server without it believes the root key
    /// that the first row of `map_keys` names.
    pub map_root: MapRoot,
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
        map_root: MapRoot::NotNamed,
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
                o.control_token =
                    Some(secret_text("--control-token", &next()?, Text::Opaque)?.into());
                i += 1;
            }
            "--token-master" => {
                let s = secret_text("--token-master", &next()?, Text::Strict)?;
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
                let s = secret_text("--webhook-secret", &next()?, Text::Opaque)?;
                o.webhook_secret = Some(s).filter(|s| !s.is_empty()).map(Into::into);
                i += 1;
            }
            "--cash-key" => {
                o.cash_key = Some(secret_text("--cash-key", &next()?, Text::Opaque)?)
                    .filter(|s| !s.is_empty())
                    .map(Into::into);
                i += 1;
            }
            "--cash-mail-to" => {
                o.cash_mail_to = Some(secret_text("--cash-mail-to", &next()?, Text::Strict)?)
                    .filter(|s| !s.is_empty());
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
            "--map-root" => {
                let v = next()?;
                o.map_root = match MapRoot::read(&v) {
                    MapRoot::Unreadable => {
                        anyhow::bail!("--map-root: no name of a root key: {v}")
                    }
                    read @ (MapRoot::NotNamed | MapRoot::Named(_)) => read,
                };
                i += 1;
            }
            "--cluster" => {
                o.cluster = next()?;
                i += 1;
            }
            "--acme-account-key" => {
                o.acme_account_key =
                    Some(secret_text("--acme-account-key", &next()?, Text::Strict)?)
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
                o.challenge_token = Some(secret_text("--challenge-token", &next()?, Text::Opaque)?)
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
                // `Some(text)`: a secret, which may be a file as the other secret switches take
                // it, and how strictly its own text is parsed later (REVIEW28 C6-1)
                let (what, secret) = match flag {
                    "--provider-secret" => ("SECRET_KEY", Some(Text::Opaque)),
                    "--provider-webhook-secret" => ("WEBHOOK_SECRET", Some(Text::Opaque)),
                    "--provider-public" => ("PUBLIC", None),
                    "--provider-api" => ("API", None),
                    // the methods switched on at the provider, a comma list (stripe=card,ideal,blik)
                    "--provider-methods" => ("METHODS", None),
                    // dLocal signs with its login and sends a second key with every request
                    "--provider-login" => ("LOGIN", None),
                    "--provider-trans-key" => ("TRANS_KEY", Some(Text::Opaque)),
                    // seconds one call to the provider may take (default 20)
                    "--provider-timeout" => ("TIMEOUT_SECS", None),
                    // the hosts of its live payment pages (pay.dlocal.com,*.ebanxpay.com)
                    "--provider-page-hosts" => ("PAGE_HOSTS", None),
                    // EBANX: our JWS key (a PKCS#8 file) and the id EBANX gave it, and the key
                    // its notifications are signed with (an SPKI file) with its fingerprint
                    "--provider-jws-key" => ("JWS_KEY", Some(Text::Strict)),
                    "--provider-jws-kid" => ("JWS_KID", None),
                    "--provider-notify-key" => ("NOTIFY_KEY", Some(Text::Strict)),
                    "--provider-notify-fingerprint" => ("NOTIFY_FINGERPRINT", None),
                    _ => ("FIELDS_PAGE", None),
                };
                let value = match secret {
                    Some(text) => secret_text(flag, value, text)?,
                    None => value.trim().to_string(),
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
            other => return Err(unknown_argument(other)),
        }
        i += 1;
    }
    anyhow::ensure!(master_set, "--token-master is required");
    anyhow::ensure!(!o.control_url.is_empty(), "--control-url is required");
    // a stray name that slipped past `secret_text` is shorter than any key; a provider's own
    // webhook secrets carry no floor here (the dev stack's Stripe stand-in is `whsec_sandbox`)
    if let Some(secret) = &o.webhook_secret {
        anyhow::ensure!(
            secret.expose().chars().count() >= WEBHOOK_SECRET_MIN_CHARS,
            "--webhook-secret: at least {WEBHOOK_SECRET_MIN_CHARS} characters (the dev stack makes 49)"
        );
    }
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

/// How strictly a secret's own text is parsed later. `Opaque` has no shape of its own, so a value
/// that looks like a path is refused; `Strict` is parsed by its consumer (base64 keys hold '/',
/// PEM and JSON hold newlines and quotes), which fails closed on a path string.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Text {
    Opaque,
    Strict,
}

/// The fewest characters `--webhook-secret` takes: the dev stack makes 49, a provider's console
/// 32 or more. A name or a typo is shorter than a key (REVIEW28 C6-1).
const WEBHOOK_SECRET_MIN_CHARS: usize = 24;

/// The error of an argument the parser does not know, in a form that cannot carry a secret: the
/// switch's name only. `--cash-key=<base64>` is a switch with its value in one word, and a word
/// that is no switch may be a value whose switch was mistyped; both were echoed to the terminal and
/// the journal (X-DELTA-OPS-CMD-27).
fn unknown_argument(arg: &str) -> anyhow::Error {
    match arg.strip_prefix("--") {
        Some(rest) => {
            let (name, with_value) = match rest.split_once('=') {
                Some((name, _)) => (name, " (its value is not shown)"),
                None => (rest, ""),
            };
            anyhow::anyhow!("unknown argument --{name}{with_value}")
        }
        None => anyhow::anyhow!(
            "unknown argument: a word of {} characters where a switch was expected (it is not shown)",
            arg.chars().count()
        ),
    }
}

/// The most a secret file may hold: a PEM, a JSON of the year's issuer keys, a token. Not a device
/// or a stream (X-DELTA-OPS-CMD-27).
const SECRET_FILE_MAX: u64 = 1 << 20;

/// `path`'s text: a regular file of at most [`SECRET_FILE_MAX`] bytes. A FIFO or a device
/// (`/dev/zero`) is refused before it is opened - it blocks or never ends - and a file that grows
/// past the cap is not read on.
pub(crate) fn read_secret_file(path: &str) -> Result<String, String> {
    use std::io::Read;
    let p = std::path::Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("it is not a regular file".to_string());
    }
    let mut text = String::new();
    std::fs::File::open(p)
        .map_err(|e| e.to_string())?
        .take(SECRET_FILE_MAX + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > SECRET_FILE_MAX {
        return Err(format!("it holds more than {SECRET_FILE_MAX} bytes"));
    }
    Ok(text)
}

/// A secret switch's value, in one of three forms:
/// - `file:PATH`: the file's text, trimmed. The explicit form: a file that cannot be read stops
///   the server, whatever the path looks like, and the value is never read as the text.
/// - a name that is a file: its text, as the dev stack passed it before `file:` (a name that
///   exists but cannot be read stops the server);
/// - else the value itself - but an `Opaque` one that looks like a path and names no file is a
///   mistyped file name and stops the server: the path string is never the secret (REVIEW28 C6-1).
///
/// An error names the flag and how long the value was, never the value (a base64 key holds '/',
/// so a key can look like a path, and refusing it must not print it to the terminal and the
/// journal) and never the text of a file (REVIEW28-delta MONEY-APPS-17). The path of a
/// `file:` form is named: it is not a secret.
fn secret_text(flag: &str, v: &str, text: Text) -> anyhow::Result<String> {
    if let Some(path) = v.strip_prefix("file:") {
        anyhow::ensure!(!path.trim().is_empty(), "{flag}: file: names no path");
        return match read_secret_file(path.trim()) {
            Ok(s) => Ok(s.trim().to_string()),
            Err(e) => anyhow::bail!("{flag}: file:{} cannot be read: {e}", path.trim()),
        };
    }
    let given = v.chars().count();
    match read_secret_file(v) {
        Ok(s) => Ok(s.trim().to_string()),
        // a name that may be a file stops the server whether it reads or not: a stat that fails (EIO,
        // EACCES, ELOOP) is not "names no file", and the path string would then be the secret (ARCH30-3)
        Err(e) if names_a_file(v) => {
            anyhow::bail!("{flag}: the file the value ({given} characters) names cannot be read: {e}")
        }
        Err(_) if text == Text::Opaque && path_shaped(v) => anyhow::bail!(
            "{flag}: the value ({given} characters) looks like a path and names no file: give a file as file:PATH, or a value that does not look like a path"
        ),
        Err(_) => Ok(v.trim().to_string()),
    }
}

/// Whether the value names something of the file system: there, or not to be told (EIO, EACCES, ELOOP:
/// a name that may be a file is treated as one). NotFound and the errors of a value that cannot be a
/// path at all - below a file (ENOTDIR), longer than a file name may be (a 4096-bit key on one line),
/// holding a NUL - name nothing: such a value is the secret itself.
fn names_a_file(v: &str) -> bool {
    use std::io::ErrorKind::{InvalidFilename, InvalidInput, NotADirectory, NotFound};
    match std::fs::metadata(v) {
        Ok(_) => true,
        Err(e) => !matches!(
            e.kind(),
            NotFound | NotADirectory | InvalidFilename | InvalidInput
        ),
    }
}

/// Whether `v` reads as a file name and not as a key: a separator, a leading '.' or '~', or the
/// ending of a file that holds a secret.
fn path_shaped(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    v.contains(['/', '\\'])
        || v.starts_with(['.', '~'])
        || [
            ".txt", ".key", ".pem", ".json", ".jwt", ".secret", ".token", ".yaml", ".env",
        ]
        .iter()
        .any(|ending| lower.ends_with(ending))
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
        map_root: o.map_root,
        cluster: o.cluster.clone(),
    };
    if prices.map_root == MapRoot::NotNamed && !o.dev {
        log::warn!("no --map-root: no price ladder counts, nothing is sold");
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
            .with_providers(payment, Some(provider_http))
            // read again after a member's removal commits, to date the row that needs no lead
            // (EDGE2-3)
            .with_clock(Box::new(azinit::util::now)),
    );
    service
        .ensure_schema()
        .await
        .map_err(|e| anyhow::anyhow!("token schema: {e}"))?;
    service
        .dev_tax_settings(azinit::util::now())
        .await
        .map_err(|e| anyhow::anyhow!("the tax settings: {}", azlin_token::error_code(&e)))?;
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
    let answer = move |request: TokRequest| {
        let service = service.clone();
        async move { service.handle(request, azinit::util::now()).await }
    };
    take_connections(listener, answer, Limits::SERVER).await
}

/// What a connection to this server is held to.
#[derive(Debug, Clone, Copy)]
struct Limits {
    /// The time for the head of a request, and for its body, and how long the peer may take nothing of the answer.
    conn: ConnLimits,
    body: Duration,
    /// Connections at once.
    connections: usize,
}

impl Limits {
    const SERVER: Limits = Limits {
        conn: ConnLimits::http1(Duration::from_secs(10), Duration::from_secs(30)),
        body: Duration::from_secs(30),
        connections: 512,
    };
}

/// Answers every connection of `listener`, held to `limits`. A connection too many is closed at once, and a peer that is
/// slow loses its own connection only.
async fn take_connections<A, F>(
    listener: tokio::net::TcpListener,
    answer: A,
    limits: Limits,
) -> anyhow::Result<i32>
where
    A: Fn(TokRequest) -> F + Clone + Send + Sync + 'static,
    F: std::future::Future<Output = azlin_token::Response> + Send + 'static,
{
    let permits = Permits::new(limits.connections);
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(taken) => taken,
            Err(e) => {
                // too many open files, for example: that ends when connections end
                log::warn!("token server: a connection was not taken: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let permit = match permits.admit() {
            Ok(permit) => permit,
            Err(refused) => {
                if refused.tell {
                    log::warn!(
                        "token server: {} connections are open, no more are taken",
                        permits.max()
                    );
                }
                continue;
            }
        };
        let answer = answer.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let answer = answer.clone();
                async move {
                    let resp = match request_of(req, peer.ip(), limits.body).await {
                        Ok(request) => answer(request).await,
                        Err(refusal) => refusal,
                    };
                    Ok::<_, std::convert::Infallible>(http_answer(resp))
                }
            });
            if let Err(e) = serve_conn(stream, svc, panicked, limits.conn).await {
                log::debug!("token server: a connection ended: {e}");
            }
        });
    }
}

/// The request with its whole body, read within `body` and up to the size that this server takes.
async fn request_of(
    req: Request<Incoming>,
    ip: std::net::IpAddr,
    body: Duration,
) -> Result<TokRequest, azlin_token::Response> {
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
    let limited =
        http_body_util::Limited::new(req.into_body(), azlin_token::MAX_BODY_BYTES.to_usize());
    let read = match tokio::time::timeout(body, limited.collect()).await {
        Ok(read) => read,
        Err(_) => {
            let why = "the request body took too long";
            return Err(azlin_token::Response::error(408, "body_too_slow", why));
        }
    };
    match read {
        Ok(b) => Ok(TokRequest {
            method,
            path,
            query,
            headers,
            body: b.to_bytes().to_vec(),
            client_ip: Some(ip.to_string()),
        }),
        Err(e) if e.is::<http_body_util::LengthLimitError>() => {
            let why = "the request body is too large";
            Err(azlin_token::Response::error(413, "body_too_large", why))
        }
        Err(e) => {
            let why = format!("the request body could not be read: {e}");
            Err(azlin_token::Response::error(400, "bad_request", why))
        }
    }
}

fn http_answer(resp: azlin_token::Response) -> Response<Full<Bytes>> {
    let mut b = Response::builder().status(resp.status);
    for (k, v) in &resp.headers {
        b = b.header(k, v);
    }
    b.body(Full::new(Bytes::from(resp.body)))
        .unwrap_or_else(|e| {
            log::error!("token server: an answer could not be built: {e}");
            panicked()
        })
}

/// The answer in the place of one that this server failed to make.
fn panicked() -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from_static(b"internal error")));
    *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
    r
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
    // new keys only for a keys file the file system says is not there: this file holds the issuer keys
    // of every year, and a stat that failed would make fresh ones and write them over it (ARCH30-3,
    // X-ARCH30-2's twin in the token server's binary)
    let existing = match file {
        Some(f) => crate::ctl::look::read_if_there(f)?,
        None => None,
    };
    let mut keys: std::collections::BTreeMap<String, String> = match existing {
        Some(bytes) => serde_json::from_slice(&bytes)?,
        None => Default::default(),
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
        // private keys: created 0600 and replaced whole, never default-mode and truncated in
        // place, so a crash leaves the old file or the new one (REVIEW28 C6-18)
        crate::ctl::config::write_private(f, serde_json::to_string(&keys)?.as_bytes())?;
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
            other => return Err(unknown_argument(other)),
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
#[path = "token_native_test.rs"]
mod limit_tests;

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

    /// X-DELTA-OPS-CMD-27: an argument the parser does not know was echoed whole, so
    /// `--cash-key=<base64>` (a switch with its value in one word) put the key on the terminal
    /// and in the journal, and so did a word that is no switch (a value whose switch was mistyped).
    /// The error names the switch and nothing of its value.
    #[test]
    fn x_delta_ops_cmd_27_an_unknown_argument_is_named_and_its_value_is_not_shown() {
        let key = "Y2FzaC1rZXktdmFsdWUtMDEyMzQ1Njc4OWFiY2RlZg==";
        let e = parse(&args(&[&format!("--cash-key={key}")]))
            .err()
            .expect("the `=` form is unknown");
        let said = format!("{e:#}");
        assert!(said.contains("--cash-key"), "{said}");
        assert!(!said.contains(key) && !said.contains("Y2FzaC1"), "{said}");
        let e = parse(&args(&["--no-such-switch"]))
            .err()
            .expect("an unknown switch");
        assert!(format!("{e:#}").contains("--no-such-switch"), "{e:#}");
        // a word that is no switch: how long it was, never what it said
        let e = parse(&args(&[key])).err().expect("a stray value");
        let said = format!("{e:#}");
        assert!(!said.contains(key) && !said.contains("Y2FzaC1"), "{said}");
        assert!(
            said.contains(&format!("{} characters", key.chars().count())),
            "{said}"
        );
        // the other parser of this file (`token keys`) says it the same way
        let e = keys(&["--tiers=AKIAKEYMATERIAL".to_string()]).expect_err("unknown");
        assert!(!format!("{e:#}").contains("AKIAKEYMATERIAL"), "{e:#}");
    }

    /// X-DELTA-OPS-CMD-27: `file:PATH` read the whole file, whatever it was - a FIFO or a device
    /// blocks or never ends. A secret file is a regular file of at most 1 MiB: a bigger one and a
    /// folder are refused in words, a small one is read as before.
    #[test]
    fn x_delta_ops_cmd_27_a_secret_file_is_a_regular_file_of_bounded_size() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small");
        std::fs::write(&small, "  s3cret-text \n").unwrap();
        let got = secret_text(
            "--control-token",
            &format!("file:{}", small.display()),
            Text::Opaque,
        )
        .expect("a small file");
        assert_eq!(got, "s3cret-text");
        let big = dir.path().join("big");
        std::fs::write(&big, vec![b'a'; (SECRET_FILE_MAX + 1) as usize]).unwrap();
        let e = secret_text(
            "--control-token",
            &format!("file:{}", big.display()),
            Text::Opaque,
        )
        .expect_err("more than the cap");
        let said = format!("{e:#}");
        assert!(
            said.contains("more than") && said.contains("--control-token"),
            "{said}"
        );
        // the bare form of the same file (a name that is a file) is bounded too
        let e = secret_text("--control-token", &big.display().to_string(), Text::Opaque)
            .expect_err("the name of a file over the cap");
        assert!(format!("{e:#}").contains("cannot be read"), "{e:#}");
        // a folder is no secret
        let e = secret_text(
            "--control-token",
            &format!("file:{}", dir.path().display()),
            Text::Opaque,
        )
        .expect_err("a folder");
        assert!(format!("{e:#}").contains("not a regular file"), "{e:#}");
        // exactly the cap is fine
        let edge = dir.path().join("edge");
        std::fs::write(&edge, vec![b'b'; SECRET_FILE_MAX as usize]).unwrap();
        let got = secret_text(
            "--control-token",
            &format!("file:{}", edge.display()),
            Text::Opaque,
        )
        .expect("a file of exactly the cap");
        assert_eq!(got.len() as u64, SECRET_FILE_MAX);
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

    /// A webhook secret as the dev stack makes one: `whsec_` and 43 characters. Made up, and in two parts, so that no scanner takes it for a real one.
    const WHSEC: &str = concat!("whsec_", "0123456789abcdefghijklmnopqrstuvwxyzABCDEFG");

    #[test]
    fn the_webhook_secret_switch_takes_a_file_or_the_value() {
        let o = parse(&args(&[])).expect("parses");
        assert_eq!(
            o.webhook_secret, None,
            "none given: every webhook is refused"
        );
        let o = parse(&args(&["--webhook-secret", WHSEC])).expect("parses");
        let shown = |o: &Opts| o.webhook_secret.as_ref().map(|s| s.expose_owned());
        assert_eq!(shown(&o).as_deref(), Some(WHSEC));
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("token-webhook-secret");
        std::fs::write(&f, format!("{WHSEC}_file\n")).expect("write");
        let o = parse(&args(&["--webhook-secret", f.to_str().expect("utf-8")])).expect("parses");
        assert_eq!(
            shown(&o).as_deref(),
            Some(format!("{WHSEC}_file").as_str()),
            "trimmed"
        );
    }

    /// REVIEW28 C6-1: a name that is no readable file used to be the secret itself, so a webhook
    /// secret typed as `webhook-secret.txt` (the runbook's own command line, run from another
    /// folder) was the HMAC key of `POST /v1/webhook/provider` and anybody who read this source
    /// could sign a `paid` event for a pending checkout.
    #[test]
    fn c6_1_a_webhook_secret_that_names_no_readable_file_stops_the_server() {
        for v in [
            "webhook-secret.txt",
            "./webhook-secret",
            "/var/lib/azlin/webhook-secret",
            "secrets/webhook.key",
        ] {
            let err = parse(&args(&["--webhook-secret", v]))
                .err()
                .unwrap_or_else(|| panic!("{v} was taken as the secret"));
            let said = err.to_string();
            assert!(said.contains("--webhook-secret"), "{said}");
        }
    }

    #[test]
    fn c6_1_an_unreadable_secret_file_is_an_error_not_the_secret() {
        let dir = tempfile::tempdir().expect("tmp");
        // a folder is something that exists and cannot be read as a file, as root too
        let folder = dir.path().join("webhook");
        std::fs::create_dir(&folder).expect("mkdir");
        let err = parse(&args(&[
            "--webhook-secret",
            folder.to_str().expect("utf-8"),
        ]))
        .err()
        .expect("a folder is no secret");
        assert!(err.to_string().contains("cannot be read"), "{err}");
        // the same for every switch that takes a secret
        for flag in ["--control-token", "--cash-key", "--challenge-token"] {
            let said = parse(&args(&[flag, folder.to_str().expect("utf-8")]))
                .err()
                .unwrap_or_else(|| panic!("{flag}: a folder was taken as the secret"))
                .to_string();
            assert!(
                said.contains(flag) && said.contains("cannot be read"),
                "{said}"
            );
        }
        // a file the user has no right to read (not for root, which reads it)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = dir.path().join("token-webhook-secret");
            std::fs::write(&f, format!("{WHSEC}\n")).expect("write");
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).expect("chmod");
            if std::fs::read_to_string(&f).is_err() {
                let err = parse(&args(&["--webhook-secret", f.to_str().expect("utf-8")]))
                    .err()
                    .expect("an unreadable file is no secret");
                assert!(err.to_string().contains("cannot be read"), "{err}");
            }
        }
    }

    #[test]
    fn c6_1_a_short_webhook_secret_is_refused() {
        for short in ["secret", "whsec_0123456789abcdefghi"] {
            // 6 and 25 characters: only the first is short
            let parsed = parse(&args(&["--webhook-secret", short]));
            assert_eq!(
                parsed.is_err(),
                short.len() < WEBHOOK_SECRET_MIN_CHARS,
                "{short}"
            );
        }
        let twenty_three = "x".repeat(WEBHOOK_SECRET_MIN_CHARS - 1);
        let err = parse(&args(&["--webhook-secret", &twenty_three]))
            .err()
            .expect("one short of the floor");
        assert!(err.to_string().contains("at least 24 characters"), "{err}");
        let enough = "x".repeat(WEBHOOK_SECRET_MIN_CHARS);
        assert!(parse(&args(&["--webhook-secret", &enough])).is_ok());
    }

    #[test]
    fn c6_1_the_provider_and_cash_switches_refuse_a_path_that_is_no_file() {
        let refused = |extra: &[&str], flag: &str| {
            let said = parse(&args(extra))
                .err()
                .unwrap_or_else(|| panic!("{flag}: a path string was taken as the secret"))
                .to_string();
            assert!(said.contains(flag), "{said}");
        };
        refused(
            &[
                "--provider",
                "gocardless:test",
                "--provider-secret",
                "gocardless=sandbox_x",
                "--provider-webhook-secret",
                "gocardless=./gc.txt",
            ],
            "--provider-webhook-secret",
        );
        refused(
            &["--provider-secret", "stripe=secrets/stripe.key"],
            "--provider-secret",
        );
        refused(
            &["--provider-trans-key", "dlocal=trans-key.txt"],
            "--provider-trans-key",
        );
        refused(&["--cash-key", "./cash.key"], "--cash-key");
        refused(&["--challenge-token", "./zone.token"], "--challenge-token");
        refused(
            &["--control-token", "token-server.control_token.txt"],
            "--control-token",
        );
    }

    /// The value form is documented (PRICES.md §13: the Stripe CLI's `whsec_` on the command line)
    /// and a base64 key holds '/': neither is a path.
    #[test]
    fn c6_1_the_value_form_still_works() {
        let shown = |o: &Opts| o.webhook_secret.as_ref().map(|s| s.expose_owned());
        let o = parse(&args(&["--webhook-secret", WHSEC])).expect("a whsec_ value");
        assert_eq!(shown(&o).as_deref(), Some(WHSEC));
        // a provider's rolled secret is "new,old", two values and no path
        let o = parse(&args(&[
            "--provider-webhook-secret",
            "stripe=whsec_new,whsec_old",
        ]))
        .expect("a rolled secret");
        assert_eq!(
            o.provider_env
                .get("PROVIDER_STRIPE_WEBHOOK_SECRET")
                .map(|s| s.expose().as_str()),
            Some("whsec_new,whsec_old")
        );
        // a token master of 0xff bytes is "////...": a key, not a path
        let slashes = azlin_proto::b64(&[0xff; 32]);
        assert!(slashes.contains('/'), "{slashes}");
        let mut a = args(&[]);
        a[1] = slashes;
        let o = parse(&a).expect("a base64 key holding '/'");
        assert_eq!(o.token_masters.len(), 1);
        // a JWT has dots in it
        let jwt = "eyJhbGciOiJFZERTQSJ9.eyJhIjoiYiJ9.c2lnbmF0dXJl";
        let o = parse(&args(&["--control-token", jwt])).expect("a JWT");
        assert_eq!(
            o.control_token.as_ref().map(|t| t.expose().as_str()),
            Some(jwt)
        );
    }

    /// REVIEW28-delta MONEY-APPS-17: a refusal printed the value it refused. The cash key is made
    /// as STANDARD base64, about half of which hold '/', so `--cash-key <value>` was refused as a
    /// path - and the key went to stderr and the journal. A refusal names the flag and how long the
    /// value was, never the value; a folder or a file that cannot be read the same.
    #[test]
    fn x_delta_money_apps_17_a_refusal_never_prints_the_value() {
        // a key of 0xfb 0xff bytes: base64 "+/" in every group
        let key = azlin_proto::b64(&[0xfb; 33]);
        assert!(key.contains('/'), "setup: {key}");
        for flag in [
            "--cash-key",
            "--webhook-secret",
            "--challenge-token",
            "--control-token",
        ] {
            let said = parse(&args(&[flag, &key]))
                .err()
                .unwrap_or_else(|| panic!("{flag}: a path-shaped value was taken"))
                .to_string();
            assert!(said.contains(flag), "{said}");
            assert!(
                !said.contains(&key),
                "{flag}: the secret is in the message: {said}"
            );
            assert!(
                said.contains(&format!("{} characters", key.chars().count())),
                "{flag}: the length says how long it was: {said}"
            );
            assert!(
                said.contains("file:PATH"),
                "{flag}: and how to give a file: {said}"
            );
        }
        // a folder (a name that exists and cannot be read): not named either
        let dir = tempfile::tempdir().expect("tmp");
        let folder = dir.path().join("hook-secret-folder");
        std::fs::create_dir(&folder).expect("mkdir");
        let name = folder.to_str().expect("utf-8");
        let said = parse(&args(&["--webhook-secret", name]))
            .err()
            .expect("a folder is no secret")
            .to_string();
        assert!(
            said.contains("cannot be read") && !said.contains(name),
            "{said}"
        );
    }

    /// REVIEW28-delta MONEY-APPS-17: the explicit form. `file:PATH` is the file, whatever its name
    /// looks like (a value is never a guess from a shape), and a file that cannot be read stops the
    /// server naming the path and never the text.
    #[test]
    fn x_delta_money_apps_17_the_file_form_reads_the_file_and_nothing_else() {
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("token-server.webhook_secret");
        std::fs::write(&f, format!("{WHSEC}_in_a_file\n")).expect("write");
        let given = format!("file:{}", f.display());
        let shown = |o: &Opts| o.webhook_secret.as_ref().map(|s| s.expose_owned());
        let o = parse(&args(&["--webhook-secret", &given])).expect("the file form");
        assert_eq!(
            shown(&o).as_deref(),
            Some(format!("{WHSEC}_in_a_file").as_str()),
            "the file's trimmed text"
        );
        // every switch that takes a secret takes it; the strict ones too
        let mut a = args(&[]);
        a[1] = given.clone();
        std::fs::write(&f, azlin_proto::b64(&[7u8; 32])).expect("write");
        assert_eq!(
            parse(&a).expect("a master in a file").token_masters.len(),
            1
        );
        for flag in ["--control-token", "--cash-key", "--challenge-token"] {
            parse(&args(&[flag, &given])).unwrap_or_else(|e| panic!("{flag}: {e}"));
        }
        // a file that is not there or cannot be read: an error naming the flag and the path
        let missing = dir.path().join("no-such-file");
        let said = parse(&args(&[
            "--webhook-secret",
            &format!("file:{}", missing.display()),
        ]))
        .err()
        .expect("no such file")
        .to_string();
        assert!(
            said.contains("--webhook-secret") && said.contains(&missing.display().to_string()),
            "{said}"
        );
        let said = parse(&args(&[
            "--webhook-secret",
            &format!("file:{}", dir.path().display()),
        ]))
        .err()
        .expect("a folder")
        .to_string();
        assert!(said.contains("cannot be read"), "{said}");
        // `file:` with nothing after it names no path, and the value is never the word
        let said = parse(&args(&["--webhook-secret", "file:"]))
            .err()
            .expect("no path")
            .to_string();
        assert!(said.contains("names no path"), "{said}");
    }

    #[test]
    fn c6_1_an_empty_secret_file_is_no_secret() {
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("token-webhook-secret");
        std::fs::write(&f, "\n").expect("write");
        let o = parse(&args(&["--webhook-secret", f.to_str().expect("utf-8")])).expect("parses");
        assert_eq!(
            o.webhook_secret, None,
            "empty: the server refuses every webhook"
        );
    }

    /// REVIEW28 C6-18: the file of the issuer PRIVATE keys was created with the umask's mode and
    /// rewritten in place.
    #[cfg(unix)]
    #[test]
    fn c6_18_the_issuer_key_file_is_private_and_replaced_whole() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("state").join("issuer-keys.json");
        let tiers = vec![azlin_token::tiers::known_tier_ids()[0].clone()];
        ensure_keys_file(Some(&f), &tiers, 2031).expect("made");
        let mode =
            |p: &std::path::Path| std::fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(&f), 0o600, "created private");
        // an older file with the default mode is replaced by a private one
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let more = vec![azlin_token::tiers::known_tier_ids()[0].clone()];
        ensure_keys_file(Some(&f), &more, 2032).expect("extended");
        assert_eq!(mode(&f), 0o600, "rewritten private");
        let kept: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(&f).expect("read")).expect("JSON");
        assert_eq!(
            kept.len(),
            2,
            "the earlier year's key stays: {:?}",
            kept.keys()
        );
        let leftovers: Vec<_> = std::fs::read_dir(f.parent().expect("dir"))
            .expect("ls")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(
            leftovers.len(),
            1,
            "no half-written copy stays: {leftovers:?}"
        );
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

    /// ARCH30-3, X-ARCH30-2's twin in the token server's binary: `azctl token keys --file F` read a keys file
    /// whose stat fails as "no keys yet", made fresh issuer keys and wrote them over it: the keys of every
    /// year gone. Now the command stops before it makes a key. (RED: it made the keys and replaced the link.)
    #[test]
    fn x_arch30_3_the_issuer_keys_file_is_not_replaced_when_its_stat_fails() {
        let dir = tempfile::tempdir().expect("tmp");
        let f = dir.path().join("keys.json");
        std::os::unix::fs::symlink("keys.json", &f).expect("a link to itself");
        let args: Vec<String> = [
            "--file",
            f.to_str().expect("utf-8"),
            "--year",
            "2031",
            "--tiers",
            "100GB",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let e = keys(&args).expect_err("a stat that fails is no 'no keys yet'");
        assert!(format!("{e:#}").contains("keys.json"), "{e:#}");
        assert!(
            std::fs::symlink_metadata(&f)
                .expect("the entry")
                .file_type()
                .is_symlink(),
            "the keys file was replaced"
        );
    }

    /// ARCH30-3: "a name that exists but cannot be read stops the server": a value that names a path whose stat
    /// fails is that name, not the secret (the path string was the value for a `Strict` text). A value that
    /// cannot be a path - a key of 400 characters is one file name too long - is still the value itself.
    #[test]
    fn x_arch30_3_a_value_that_names_a_path_that_cannot_be_looked_at_is_not_the_secret() {
        let dir = tempfile::tempdir().expect("tmp");
        let l = dir.path().join("secret-token");
        std::os::unix::fs::symlink("secret-token", &l).expect("a link to itself");
        let v = l.to_str().expect("utf-8");
        for text in [Text::Opaque, Text::Strict] {
            let e = secret_text("--control-token", v, text)
                .expect_err("a path that cannot be looked at is no secret value");
            let said = format!("{e:#}");
            assert!(said.contains("cannot be read"), "{said}");
            assert!(!said.contains(v), "the value is never printed: {said}");
        }
        let long = "A".repeat(400);
        assert_eq!(
            secret_text("--cash-key", &long, Text::Strict).expect("a long key"),
            long
        );
        assert_eq!(
            secret_text("--cash-key", &long, Text::Opaque).expect("a long key"),
            long
        );
    }
}
