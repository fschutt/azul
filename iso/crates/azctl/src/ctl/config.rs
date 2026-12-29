//! `ctl`'s own configuration (`~/.config/azlin/ctl.toml`): environments (trial / live, D46), the secrets
//! repo location (D60), build settings. Secrets never go in here; they live in the keychain.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::env::Env;
use super::keychain;

/// Writes a file only its owner reads (created 0600 on unix, before its first byte): a new file
/// beside it, synced, renamed over `path`, and the folder synced
/// ([`azinit::util::durable::DurableFile`]), so a crash, a power cut or a full disk leaves the old
/// file or the new one, never half of one. The parent folders are made as needed.
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    azinit::util::durable::DurableFile::secret(path)
        .replace_creating_dirs(bytes)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// Writes the node.toml of a node as [`write_private`] does: it holds the seed and the database token.
///
/// # Errors
/// The node could not start with it ([`azinit::contract::started::fits`]), for example because it names
/// twenty public keys of 3.5 KB each. Said here, a person reads it. Said by a server that starts, only its console has it.
pub fn write_node_toml(
    path: &std::path::Path,
    node: &azlin_proto::node_toml::NodeToml,
) -> anyhow::Result<()> {
    azinit::contract::started::fits(node)
        .map_err(|why| anyhow::anyhow!("{} is not written: {why}", path.display()))?;
    write_private(path, node.to_toml().as_bytes())
}

/// A secret argument: `-` reads it from stdin (one line, seen by nothing else), anything else is
/// the secret itself, flagged `true`: it came on the command line, which the shell keeps in its
/// history and `ps` shows while azctl runs.
pub fn secret_value(
    value: &str,
    stdin: &mut dyn std::io::BufRead,
) -> anyhow::Result<(String, bool)> {
    if value != "-" {
        return Ok((value.to_string(), true));
    }
    let mut line = String::new();
    stdin.read_line(&mut line)?;
    let v = line.trim_end_matches(['\r', '\n']).to_string();
    anyhow::ensure!(!v.is_empty(), "no secret on stdin");
    Ok((v, false))
}

/// [`secret_value`] from the run's stdin; a secret on the command line is said once.
/// Under `--json` nothing is read from stdin (the contract), so `-` is a usage error there.
pub fn secret_arg(value: &str, what: &str) -> anyhow::Result<String> {
    if value == "-" && super::out::json() {
        return Err(super::out::err(
            super::out::USAGE,
            format!("{what}: --json reads nothing from stdin"),
        ));
    }
    let (v, on_argv) = crate::ctx::with_stdin(|stdin| secret_value(value, stdin))?;
    if on_argv {
        say!("warning: {what} came on the command line (the shell history keeps it, `ps` shows it): pass `-` and type or pipe it instead");
    }
    Ok(v)
}

pub fn config_dir() -> PathBuf {
    if let Ok(d) = crate::ctx::var("AZLIN_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    let home = crate::ctx::var("HOME")
        .or_else(|_| crate::ctx::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("azlin")
}

pub fn config_path() -> PathBuf {
    config_dir().join("ctl.toml")
}

/// The operator's copy of node `name`'s node.toml (`<config dir>/nodes/<name>.toml`): its path and
/// its text; `None` when there is no copy (the callers that keep a copy in step have nothing to
/// do then). A copy that exists and cannot be read - a root-owned one a `sudo azctl node
/// provision` left, a folder in its place - is the error, never "no copy": it was, and a later
/// `node move` wrote the node's stale settings (X-DELTA-OPS-CMD-24).
///
/// # Errors
/// The copy is there and does not read.
pub fn node_copy(name: &str) -> anyhow::Result<Option<(PathBuf, String)>> {
    let path = config_dir().join("nodes").join(format!("{name}.toml"));
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some((path, text))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!(
            "{}: the copy of {name}'s node.toml cannot be read ({e}): it is not taken for no copy",
            path.display()
        )),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CtlConfig {
    /// The default environment (`trial` unless set otherwise).
    #[serde(default = "default_env")]
    pub env: String,
    #[serde(default)]
    pub envs: BTreeMap<String, EnvConfig>,
    #[serde(default)]
    pub secrets: SecretsConfig,
    #[serde(default)]
    pub build: BuildConfig,
    /// Where the release images are built (`[ci]`): the Setup page's "build in CI".
    #[serde(default)]
    pub ci: CiConfig,
}

/// The image build in CI (`[ci]`); the token that starts it is in the key store, never here.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CiConfig {
    /// The GitHub repository the build runs in (`owner/name`); none: the source folder's remote.
    #[serde(default)]
    pub repo: Option<String>,
    /// The workflow file that builds the images; none: `iso-image.yml`.
    #[serde(default)]
    pub workflow: Option<String>,
}

fn default_env() -> String {
    "trial".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EnvConfig {
    /// `libsql://<db>-<org>.turso.io`; the token is in the keychain as `<env>/turso-token`.
    #[serde(default)]
    pub turso_url: Option<String>,
    /// Public domain for blocks and nodes (`s3.azlin.io`).
    #[serde(default)]
    pub domain: Option<String>,
    /// The optional second domain at a DNS provider of its own (§7.12); empty = skipped.
    #[serde(default)]
    pub failover_domain: Option<String>,
    /// The provider that keeps the failover domain's zone (none: the environment's only provider
    /// that keeps DNS records).
    #[serde(default)]
    pub failover_dns: Option<String>,
    #[serde(default)]
    pub cloudflare_zone: Option<String>,
    /// Where the token server runs (for `ctl` calls and tests).
    #[serde(default)]
    pub token_server: Option<String>,
    /// The healthchecks.io ping URL of configs written before it moved into the keychain
    /// (`<env>/healthchecks-ping`); read last (`alerts::PING_SOURCES`). The alert webhooks live in
    /// the keychain and the secrets repo only.
    #[serde(default)]
    pub healthchecks_ping: Option<String>,
    /// The nodes' admin port (9100 in production, §7.1).
    #[serde(default)]
    pub admin_port: Option<u16>,
    /// Where the operator works from (CIDRs): `firewall sync` opens 9100 and 22 to these only.
    #[serde(default)]
    pub admin_from: Vec<String>,
    /// The resolvers `node provision` writes into node.toml ([`EnvConfig::node_dns`]).
    #[serde(default)]
    pub dns: Vec<String>,
    /// The NTP servers `node provision` writes into node.toml (none: the node's defaults,
    /// `azlin_proto::node_toml::DEFAULT_NTP`; `off`: none).
    #[serde(default)]
    pub ntp: Vec<String>,
    /// Whether `node provision` turns the node firewall on (node.toml `[firewall] enabled`);
    /// none: [`EnvConfig::node_firewall_on`] decides.
    #[serde(default)]
    pub node_firewall: Option<bool>,
    /// How many days `backup export --offsite` keeps the older exports in the off-site copy (and
    /// in `--dir`); none: [`DEFAULT_BACKUP_KEEP_DAYS`].
    #[serde(default)]
    pub backup_keep_days: Option<azlin_proto::units::Days>,
    /// When `backup schedule`'s daily export runs, `HH:MM` on this computer's clock; none:
    /// [`DEFAULT_BACKUP_AT`].
    #[serde(default)]
    pub backup_at: Option<String>,
    /// The environment's own settings of its cloud services, by Worker (`token-server`,
    /// `watcher`): an upper-case name a setting of the Worker over its `wrangler.toml`, `domain`
    /// the address it answers at (`workers::with_overrides`). AzCtl's go-live screens write them
    /// (the certificates' challenge zone, the payment providers); never a secret.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub worker_vars: BTreeMap<String, BTreeMap<String, String>>,
    /// The environment's providers by the name the operator gave each: a provider type and that
    /// type's fields that are no secrets (`azctl providers add|set|remove`; the secret fields live
    /// in the secrets repo).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<String, super::providers::ProviderConfig>,
}

impl EnvConfig {
    /// The environment's own settings of the Worker `worker` (none set: empty).
    pub fn worker_settings(&self, worker: &str) -> BTreeMap<String, String> {
        self.worker_vars.get(worker).cloned().unwrap_or_default()
    }

    /// Whether provisioned nodes get the node firewall.
    pub fn node_firewall_on(&self) -> bool {
        self.node_firewall.unwrap_or(true)
    }
}

/// How long the off-site copy keeps an export by default.
pub const DEFAULT_BACKUP_KEEP_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(30);
/// When the daily export runs by default.
pub const DEFAULT_BACKUP_AT: (u8, u8) = (3, 30);

/// What a provisioned node asks unless `dns` says otherwise: Quad9, Cloudflare and Google - three
/// operators, so one operator's outage leaves two (D36; s3d adds DoT/DoH fallbacks and
/// a serve-stale cache on top). A provider's own resolver goes in `envs.<env>.dns`.
pub const DEFAULT_NODE_DNS: [&str; 3] = ["9.9.9.9", "1.1.1.1", "8.8.8.8"];

impl EnvConfig {
    /// The resolvers for a provisioned node's node.toml: `dns`, else [`DEFAULT_NODE_DNS`].
    pub fn node_dns(&self) -> Vec<String> {
        if self.dns.is_empty() {
            DEFAULT_NODE_DNS.iter().map(|s| s.to_string()).collect()
        } else {
            self.dns.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SecretsConfig {
    /// Any git remote, a local path or a USB stick (D60). `ctl` keeps a clone under the config dir.
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub clone_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BuildConfig {
    #[serde(default)]
    pub cache_dir: Option<String>,
    #[serde(default)]
    pub cache_bucket: Option<String>,
    #[serde(default)]
    pub cache_endpoint: Option<String>,
    /// How to run the Linux build container on macOS: `docker`, `podman`, `nerdctl` (colima / OrbStack).
    #[serde(default)]
    pub container_runtime: Option<String>,
}

impl CtlConfig {
    pub fn load() -> anyhow::Result<CtlConfig> {
        let p = config_path();
        // the defaults only for a file the file system says is not there: a stat that fails would be "no
        // settings", and the next `config set` would save the defaults over the operator's (ARCH30-3)
        let Some(s) = super::look::read_to_string_if_there(&p)? else {
            return Ok(CtlConfig {
                env: default_env(),
                ..Default::default()
            });
        };
        Ok(toml::from_str(&s)?)
    }

    pub fn save(&self) -> anyhow::Result<()> {
        write_private(&config_path(), toml::to_string_pretty(self)?.as_bytes())
    }

    pub fn env_config(&self, env: &str) -> EnvConfig {
        self.envs.get(env).cloned().unwrap_or_default()
    }

    /// `AZLIN_TURSO_URL` wins (CI) outside live ([`super::env::var`]), then the environment's
    /// config.
    pub fn turso_url(&self, env: &str) -> Option<String> {
        super::env::var(Env::of(env), "AZLIN_TURSO_URL").or_else(|| self.env_config(env).turso_url)
    }

    pub fn turso_token(&self, env: &str) -> Option<String> {
        super::env::var(Env::of(env), "AZLIN_TURSO_TOKEN")
            // gate:keychain::get_lenient( allow: the environment's first and the key store's second: one that cannot be read is said by the store and reads as no token, which every caller turns into not_configured or a refusal, and nothing is made or written from it [X-DELTA-STRUCT-KIT-9]
            .or_else(|| keychain::get_lenient(&secret_name(env, "turso-token")))
    }

    /// The public domain of the environment's blocks and nodes (`b1.<domain>`, `n1.<domain>`):
    /// `AZLIN_DOMAIN` wins (CI, a local stack) outside live (K10-3: never a live node's hostname
    /// or DNS records), then the environment's `domain`, then the built-in [`default_domain`]. One
    /// answer for every command (`node provision`, `overflow up`, `lb sync`, `dns rdns`,
    /// `cert status`).
    pub fn domain(&self, env: &str) -> String {
        domain_from(
            super::env::var(Env::of(env), "AZLIN_DOMAIN").as_deref(),
            self.env_config(env).domain.as_deref(),
            env,
        )
    }

    /// How long the off-site copy keeps `env`'s older exports.
    pub fn backup_keep_days(&self, env: &str) -> azlin_proto::units::Days {
        self.env_config(env)
            .backup_keep_days
            .unwrap_or(DEFAULT_BACKUP_KEEP_DAYS)
    }

    /// When `env`'s daily export runs (hour, minute).
    pub fn backup_at(&self, env: &str) -> (u8, u8) {
        self.env_config(env)
            .backup_at
            .as_deref()
            .and_then(hour_minute)
            .unwrap_or(DEFAULT_BACKUP_AT)
    }

    /// `key=value` from `ctl config set`: dotted keys `env`, `envs.<env>.<field>`, `secrets.repo`,
    /// `build.<field>`, `ci.<field>` (providers: `azctl providers`). An address that carries a
    /// token or a password is refused: ctl.toml is a plain file (ARCH27 K11).
    pub fn set(&mut self, key: &str, value: &str) -> anyhow::Result<()> {
        if url_carries_secret(value) {
            return Err(super::out::err(
                super::out::USAGE,
                format!(
                    "{key}: the address carries a token or a password, and ctl.toml is a plain file: \
                     give the address without it, and the token apart (it goes to this computer's \
                     key store)"
                ),
            ));
        }
        let parts: Vec<&str> = key.split('.').collect();
        match parts.as_slice() {
            ["env"] => self.env = value.into(),
            ["secrets", "repo"] => self.secrets.repo = some(value),
            ["secrets", "clone_dir"] => self.secrets.clone_dir = some(value),
            ["build", "cache_dir"] => self.build.cache_dir = some(value),
            ["build", "cache_bucket"] => self.build.cache_bucket = some(value),
            ["build", "cache_endpoint"] => self.build.cache_endpoint = some(value),
            ["build", "container_runtime"] => self.build.container_runtime = some(value),
            ["ci", "repo"] => self.ci.repo = some(value),
            ["ci", "workflow"] => self.ci.workflow = some(value),
            ["envs", env, "worker_vars", worker, name] => {
                anyhow::ensure!(
                    super::workers::Worker::parse(worker).is_some(),
                    "envs.{env}.worker_vars.{worker}: the Workers are token-server and watcher"
                );
                anyhow::ensure!(
                    *name == super::workers::DOMAIN_KEY || super::workers::is_var_name(name),
                    "envs.{env}.worker_vars.{worker}.{name}: a setting is an upper-case name or domain"
                );
                let worker = super::workers::Worker::parse(worker).map_or(*worker, |w| w.name());
                let e = self.envs.entry(env.to_string()).or_default();
                let vars = e.worker_vars.entry(worker.to_string()).or_default();
                if value.trim().is_empty() {
                    vars.remove(*name);
                } else {
                    vars.insert(name.to_string(), value.trim().to_string());
                }
                if vars.is_empty() {
                    e.worker_vars.remove(worker);
                }
            }
            ["envs", env, field] => {
                let e = self.envs.entry(env.to_string()).or_default();
                match *field {
                    "turso_url" => e.turso_url = some(value),
                    "domain" => e.domain = some(value),
                    "failover_domain" => e.failover_domain = some(value),
                    "failover_dns" => e.failover_dns = some(value),
                    "cloudflare_zone" => e.cloudflare_zone = some(value),
                    "token_server" => e.token_server = some(value),
                    "healthchecks_ping" => e.healthchecks_ping = some(value),
                    "admin_port" => e.admin_port = value.parse().ok(),
                    // IPv4 ranges, written as the nodes write them (REVIEW28 C2-6: a name or an
                    // IPv6 address was kept and became `x/32` at the provider), read by the rule
                    // of the build the environment's nodes run: a release environment refuses a
                    // list of half the internet or more, which its nodes would clear and close
                    // the admin port to everyone (B2-4). An empty value unsets it.
                    "admin_from" => {
                        let ranges = list(value);
                        e.admin_from = if ranges.is_empty() {
                            Vec::new()
                        } else {
                            Env::of(env)
                                .admin_from(&ranges)
                                .map(|from| from.to_strings())
                                .map_err(|m| {
                                    super::out::err(super::out::USAGE, format!("{key}: {m}"))
                                })?
                        };
                    }
                    "dns" => e.dns = list(value),
                    "ntp" => e.ntp = list(value),
                    "backup_keep_days" => {
                        e.backup_keep_days = match value
                            .trim()
                            .parse::<i64>()
                            .ok()
                            .and_then(azlin_proto::units::Days::from_i64)
                        {
                            Some(n) if n.get() >= 1 => Some(n),
                            _ => anyhow::bail!(
                                "envs.{env}.backup_keep_days is a number of days, 1 to 36525, not {value:?}"
                            ),
                        }
                    }
                    "backup_at" => {
                        anyhow::ensure!(
                            hour_minute(value).is_some(),
                            "envs.{env}.backup_at is a time of day as HH:MM, not {value:?}"
                        );
                        e.backup_at = some(value.trim());
                    }
                    "node_firewall" => {
                        e.node_firewall = match value.trim() {
                            "true" | "on" | "yes" | "1" => Some(true),
                            "false" | "off" | "no" | "0" => Some(false),
                            "" => None,
                            other => anyhow::bail!(
                                "envs.{env}.node_firewall is true or false, not {other:?}"
                            ),
                        }
                    }
                    other => anyhow::bail!("unknown field envs.{env}.{other}"),
                }
            }
            _ => anyhow::bail!("unknown config key {key}"),
        }
        Ok(())
    }
}

/// `HH:MM` as (hour, minute); none for anything else.
pub fn hour_minute(v: &str) -> Option<(u8, u8)> {
    let (h, m) = v.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u8, u8) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// Whether `url` carries a credential: a password before its host (`user:pass@host`), any user
/// part of a web address (`https://ghp_xxx@github.com/..`: a token goes there, REVIEW28 C6-17),
/// or a value the scrubber takes for a secret (`?authToken=..`, `token=`, `password=`, a JWT).
/// Such an address must not be kept in ctl.toml, a plain file (ARCH27 K11). The user of an `ssh://`
/// address (`git@host`) is a name, not a credential.
#[must_use]
pub fn url_carries_secret(url: &str) -> bool {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some((userinfo, _)) = authority.rsplit_once('@') {
            let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
            if userinfo.contains(':') || (web && !userinfo.is_empty()) {
                return true;
            }
        }
    }
    azlin_proto::scrub::scrub_secrets(url) != url
}

fn some(v: &str) -> Option<String> {
    (!v.is_empty()).then(|| v.to_string())
}

/// A comma-separated `config set` value as a list (blank entries dropped).
fn list(v: &str) -> Vec<String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// [`CtlConfig::domain`] from its sources: `var` (`AZLIN_DOMAIN`), the environment's `domain`, the
/// built-in default.
fn domain_from(var: Option<&str>, configured: Option<&str>, env: &str) -> String {
    let given = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    given(var)
        .or_else(|| given(configured))
        .unwrap_or_else(|| default_domain(env).to_string())
}

/// The built-in public domain of an environment: live's, the local stack's test domain (where its
/// nodes get their own certificates, so no production name shows in a local log), or the trial's
/// for every other one.
pub fn default_domain(env: &str) -> &'static str {
    match Env::of(env) {
        Env::Live => "s3.azlin.io",
        Env::Dev => super::testing::acme_mock::LOCAL_DOMAIN,
        Env::Trial => "s3-trial.azlin.io",
    }
}

pub fn secret_name(env: &str, name: &str) -> String {
    format!("{env}/{name}")
}

/// Asks on the run's stdout and reads the answer from its stdin; a run without stdin (the GUI's)
/// answers the default, as a closed stdin does.
pub fn prompt(label: &str, default: Option<&str>) -> anyhow::Result<String> {
    match default {
        Some(d) if !d.is_empty() => out_text!("{label} [{d}]: "),
        _ => out_text!("{label}: "),
    }
    let mut line = String::new();
    crate::ctx::read_line(&mut line)?;
    let v = line.trim().to_string();
    Ok(if v.is_empty() {
        default.unwrap_or("").to_string()
    } else {
        v
    })
}

pub fn prompt_secret(label: &str) -> anyhow::Result<String> {
    // Without a terminal crate: read a line; the value never goes to a file, only to the keychain.
    out_text!("{label} (input is not hidden; paste and press enter): ");
    let mut line = String::new();
    crate::ctx::read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Asks `question` (y/N); `yes` answers it. Under `--json` nobody reads stdin: the question becomes
/// a `needs_confirmation` error (the GUI shows the plan of `--dry-run`, then runs with `--yes`).
pub fn confirm(question: &str, yes: bool) -> anyhow::Result<bool> {
    if yes {
        return Ok(true);
    }
    if super::out::json() {
        return Err(super::out::needs_confirmation(question));
    }
    let a = prompt(&format!("{question} [y/N]"), Some("n"))?;
    Ok(matches!(a.as_str(), "y" | "Y" | "yes"))
}

/// `azctl init`: the interactive first-time setup. Asks for everything the Turso setup needs and stores
/// the secrets in the keychain, the rest in `ctl.toml`.
pub async fn init_interactive(
    env_arg: Option<String>,
    non_interactive: bool,
) -> anyhow::Result<()> {
    let mut cfg = CtlConfig::load()?;
    outln!("azctl setup. Secrets go to: {}", keychain::describe());
    outln!("Configuration file: {}", config_path().display());
    let env = match env_arg {
        Some(e) => e,
        None if non_interactive => cfg.env.clone(),
        None => prompt("Environment to set up (trial | live)", Some(&cfg.env))?,
    };
    anyhow::ensure!(
        [super::env::TRIAL, super::env::LIVE].contains(&env.as_str()),
        "environment must be trial or live"
    );
    let mut e = cfg.env_config(&env);
    if non_interactive {
        e.turso_url = crate::ctx::var("AZLIN_TURSO_URL").ok().or(e.turso_url);
        if let Ok(t) = crate::ctx::var("AZLIN_TURSO_TOKEN") {
            keychain::put(&secret_name(&env, "turso-token"), "the Turso token", &t)?;
        }
    } else {
        outln!("\nTurso (the admin plane, §4.6). Create the database with `turso db create azlin-{env}` and a token with\n`turso db tokens create azlin-{env}` (a full-access token for ctl; node tokens are minted by ctl).");
        e.turso_url = some(&prompt(
            "Turso URL (libsql://...; for local sqld: libsql://127.0.0.1:8080?tls=0)",
            e.turso_url.as_deref(),
        )?);
        let token = prompt_secret("Turso token for ctl (leave empty to keep the stored one)")?;
        if !token.is_empty() {
            keychain::put(&secret_name(&env, "turso-token"), "the Turso token", &token)?;
            outln!(
                "  stored in the keychain as {}",
                secret_name(&env, "turso-token")
            );
        }
        outln!("\nNode tokens. Turso Cloud accepts only tokens it minted: `azctl node provision` mints each node's\nat Turso's Platform API and the token server renews them (§4.9). Put a Platform API token scoped to\nthis environment's group and db:mint-token into the secrets repo:\n  azctl secrets set {env}/token-server.turso_api_token <token>\n  azctl secrets set {env}/token-server.turso_org <org slug>\n  azctl secrets set {env}/token-server.turso_database azlin-{env}\nA local sqld (--auth-jwt-key-file) takes tokens from the JWT seed below instead.");
        let local = super::fleet::local_sqld(e.turso_url.as_deref());
        if !local {
            outln!(
                "  {}: not a local sqld, no JWT seed needed",
                e.turso_url.as_deref().unwrap_or("(no URL)")
            );
        } else {
            // only a key store that says it holds none gets one: a store that could not be read
            // stops the init (a new seed over the stored one would orphan the database's tokens)
            let name = secret_name(&env, "jwt-seed");
            match keychain::seen(&name, "the JWT seed")? {
                keychain::Seen::Absent(none) => {
                    let seed = azlin_proto::keys::Seed::generate();
                    keychain::create(none, &name, &seed.to_b64())
                        .map_err(|m| anyhow::anyhow!(m))?;
                    outln!("  generated and stored as {name}");
                }
                keychain::Seen::Found(..) => outln!("  already present"),
            }
        }
        outln!("\nThe token master secret (derives the block secrets that verify temporary credentials, §4.9).");
        // as the seed: a new master over the stored one would orphan every block secret sealed
        // under it
        let master = secret_name(&env, "token-master");
        match keychain::seen(&master, "the token master")? {
            keychain::Seen::Absent(none) => {
                keychain::create(
                    none,
                    &master,
                    &azlin_proto::b64(&azlin_proto::random_vec(32)),
                )
                .map_err(|m| anyhow::anyhow!(m))?;
                outln!("  generated and stored as {master}");
            }
            keychain::Seen::Found(..) => outln!("  already present"),
        }
        outln!("\nOptional, for later commands (enter to skip):");
        e.domain = some(&prompt(
            "Public domain for blocks and nodes",
            e.domain.as_deref().or(Some(default_domain(&env))),
        )?);
        e.failover_domain = some(&prompt(
            "Failover domain, at a DNS provider of its own (empty = off)",
            e.failover_domain.as_deref(),
        )?);
        e.token_server = some(&prompt("Token server URL", e.token_server.as_deref())?);
        cfg.secrets.repo = some(&prompt(
            "Secrets repo (git URL or path, D60)",
            cfg.secrets.repo.as_deref(),
        )?);
        // URLs that are capabilities: into the keychain, never the config file
        for (question, name) in [
            (
                "Discord webhook URL for alerts (empty to skip)",
                "discord-webhook",
            ),
            (
                "Second alert channel, a plain JSON webhook URL (empty to skip)",
                "alert-webhook",
            ),
            (
                "healthchecks.io ping URL (empty to skip)",
                "healthchecks-ping",
            ),
        ] {
            let value = prompt_secret(question)?;
            if !value.is_empty() {
                keychain::put(&secret_name(&env, name), &format!("the {name} URL"), &value)?;
            }
        }
    }
    cfg.envs.insert(env.clone(), e);
    cfg.env = env.clone();
    cfg.save()?;
    outln!("\nSaved {}. Next: `azctl schema apply --env {env}` to create the tables, then `azctl block create ...`.", config_path().display());
    Ok(())
}

/// `config show --json`: the configuration (never a secret: those live in the keychain), what this
/// run would connect to, and the dev environment when one runs.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigDoc {
    pub default_env: String,
    pub config_path: String,
    pub keychain: String,
    pub envs: BTreeMap<String, EnvConfig>,
    pub secrets: SecretsConfig,
    pub effective: Effective,
    /// The effective environment's providers with their types' capabilities and choices (what
    /// AzCtl decides its provider cards from, no keychain needed).
    pub providers: Vec<super::providers::configured::ProviderView>,
    pub dev: Option<DevInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Effective {
    pub env: String,
    /// The Turso URL a command of `env` connects to (`AZLIN_TURSO_URL` wins; dev: its local sqld).
    pub turso_url: Option<String>,
    pub domain: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevInfo {
    pub running: bool,
    pub control_url: String,
    pub endpoint: String,
    pub token_url: String,
    pub state_dir: String,
}

/// The configuration as `config show --json` answers it, for `env`.
pub fn config_doc(cfg: &CtlConfig, env: &str) -> ConfigDoc {
    let dev = super::dev::load_dev().ok().map(|d| DevInfo {
        running: true,
        control_url: d.control_url.clone(),
        endpoint: d.endpoint.clone(),
        token_url: d.token_url.clone(),
        state_dir: super::dev::state_dir().to_string_lossy().to_string(),
    });
    let turso_url = if Env::of(env).is_dev() {
        dev.as_ref().map(|d| d.control_url.clone())
    } else {
        cfg.turso_url(env)
    };
    ConfigDoc {
        default_env: cfg.env.clone(),
        config_path: config_path().to_string_lossy().to_string(),
        keychain: keychain::describe(),
        envs: cfg.envs.clone(),
        secrets: cfg.secrets.clone(),
        effective: Effective {
            env: env.to_string(),
            turso_url,
            domain: cfg.domain(env),
        },
        providers: super::providers::configured::list_doc(cfg, env).providers,
        dev,
    }
}

#[cfg(test)]
mod tests {
    /// The node firewall is the only filter in front of the admin and cluster ports on a server
    /// whose provider offers none: an environment that says nothing gets it.
    #[test]
    fn an_environment_that_says_nothing_provisions_nodes_with_the_firewall_on() {
        let e = super::EnvConfig::default();
        assert!(e.node_firewall_on());
        let off = super::EnvConfig {
            node_firewall: Some(false),
            ..Default::default()
        };
        assert!(!off.node_firewall_on(), "an explicit off stays off");
    }

    /// The node reads its settings once, at the start, and takes 64 KiB. A node.toml with more is refused here,
    /// and the file that was there stays.
    #[test]
    fn a_node_toml_that_the_node_could_not_start_with_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.toml");
        let mut node = azlin_proto::node_toml::NodeToml::parse(&format!(
            "node_id = 7\nseed = \"base64:{}=\"\ncontrol_token = \"t\"\n",
            "A".repeat(43)
        ))
        .unwrap();
        super::write_node_toml(&path, &node).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(String::from_utf8_lossy(&before), node.to_toml());

        node.tls.extra_roots = vec!["x".repeat(azinit::contract::started::SETTINGS_MAX)];
        let why = super::write_node_toml(&path, &node)
            .unwrap_err()
            .to_string();
        assert!(why.contains("at most 65536"), "{why}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    use super::*;

    #[test]
    fn under_json_a_question_is_an_error_unless_yes_answers_it() {
        assert!(
            confirm("anything?", true).unwrap(),
            "--yes answers every question"
        );
        super::super::out::set_json(true);
        let e = confirm("order 3 servers?", false).expect_err("nobody reads stdin under --json");
        assert_eq!(super::super::out::kind_of(&e), "needs_confirmation");
        assert!(e.to_string().contains("order 3 servers?"), "{e}");
    }

    #[test]
    fn the_config_document_never_holds_a_token_and_names_the_turso_url_of_the_env() {
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.turso_url", "libsql://azlin-trial-x.turso.io")
            .unwrap();
        let doc = config_doc(&cfg, "trial");
        let text = serde_json::to_string(&doc).unwrap();
        assert!(!text.contains("token\":\"ey"), "{text}");
        if crate::ctx::var("AZLIN_TURSO_URL").is_err() {
            assert_eq!(
                doc.effective.turso_url.as_deref(),
                Some("libsql://azlin-trial-x.turso.io")
            );
        }
        assert_eq!(doc.effective.env, "trial");
    }

    #[test]
    fn every_command_names_the_trial_nodes_under_the_trial_domain_as_lb_sync_does() {
        assert_eq!(domain_from(None, None, "trial"), "s3-trial.azlin.io");
        assert_eq!(domain_from(None, None, "live"), "s3.azlin.io");
        let cfg = CtlConfig::default();
        assert_eq!(
            domain_from(None, cfg.env_config("trial").domain.as_deref(), "trial"),
            "s3-trial.azlin.io"
        );
    }

    #[test]
    fn the_backups_keep_their_days_and_run_at_their_hour_as_configured() {
        let mut cfg = CtlConfig::default();
        assert_eq!(cfg.backup_keep_days("trial"), DEFAULT_BACKUP_KEEP_DAYS);
        assert_eq!(cfg.backup_at("trial"), DEFAULT_BACKUP_AT);
        cfg.set("envs.trial.backup_keep_days", "90").unwrap();
        cfg.set("envs.trial.backup_at", "04:05").unwrap();
        assert_eq!(
            cfg.backup_keep_days("trial"),
            azlin_proto::units::Days::new(90)
        );
        assert_eq!(cfg.backup_at("trial"), (4, 5));
        assert_eq!(cfg.backup_keep_days("live"), DEFAULT_BACKUP_KEEP_DAYS);
        assert!(
            cfg.set("envs.trial.backup_keep_days", "0").is_err(),
            "an export is kept a day at least"
        );
        // K8 PATTERN: a day count past 100 years is refused, not multiplied into a wrap
        assert!(cfg
            .set("envs.trial.backup_keep_days", "4294967295")
            .is_err());
        for bad in ["25:00", "4", "04:60", "x"] {
            assert!(cfg.set("envs.trial.backup_at", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_local_stack_names_its_blocks_and_nodes_under_its_test_domain() {
        // where its nodes get their own certificates: no production name in a local log
        assert_eq!(
            domain_from(None, None, crate::ctl::dev::DEV_ENV),
            crate::ctl::testing::acme_mock::LOCAL_DOMAIN
        );
    }

    #[test]
    fn the_configured_domain_wins_over_the_default_and_azlin_domain_over_both_outside_live() {
        assert_eq!(
            domain_from(None, Some("s3.local.test"), "dev"),
            "s3.local.test"
        );
        // the variable is a trial's (CI's); live never hands it over (CtlConfig::domain, K10-3)
        assert_eq!(
            domain_from(Some(" s3.ci.test "), Some("s3.local.test"), "trial"),
            "s3.ci.test"
        );
        assert_eq!(domain_from(Some(""), None, "live"), "s3.azlin.io");
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.domain", "s3.example.test").unwrap();
        assert_eq!(
            domain_from(None, cfg.env_config("trial").domain.as_deref(), "trial"),
            "s3.example.test"
        );
    }

    #[test]
    fn a_provisioned_node_asks_the_resolvers_and_ntp_servers_its_environment_names() {
        let mut cfg = CtlConfig::default();
        cfg.set("envs.trial.dns", "1.1.1.1, 9.9.9.9").unwrap();
        cfg.set("envs.trial.ntp", "time.cloudflare.com").unwrap();
        let e = cfg.env_config("trial");
        assert_eq!(
            e.node_dns(),
            vec!["1.1.1.1".to_string(), "9.9.9.9".to_string()]
        );
        assert_eq!(e.ntp, vec!["time.cloudflare.com".to_string()]);
        assert_eq!(
            EnvConfig::default().node_dns(),
            vec![
                "9.9.9.9".to_string(),
                "1.1.1.1".to_string(),
                "8.8.8.8".to_string()
            ],
            "Quad9, Cloudflare and Google unless the environment names others: one operator's \
             outage leaves two (D36)"
        );
        cfg.set("envs.trial.ntp", "").unwrap();
        assert!(
            cfg.env_config("trial").ntp.is_empty(),
            "empty: the node's defaults"
        );
    }

    /// `azctl init` for `env` with `answers` typed in, over `store` (a key store double); the
    /// run's configuration lives in `dir`.
    async fn init_with(
        store: &std::sync::Arc<keychain::tests::Counting>,
        dir: &std::path::Path,
        answers: &str,
    ) -> anyhow::Result<()> {
        let io = keychain::tests::run_with(store, dir)
            .with_stdin(std::io::Cursor::new(answers.to_string()));
        let (_run, _entered) = crate::ctx::begin(io);
        init_interactive(Some("trial".into()), false).await
    }

    /// ARCH28 AR3-2 N-2: `azctl init` made the JWT seed when `keychain::get(jwt-seed)` was none,
    /// which a keychain that could not be read says too: a new seed was stored over the one there,
    /// and the local database's tokens (minted from it) stopped being the ones it was made for.
    #[tokio::test]
    async fn x_ar3_n2_init_makes_no_jwt_seed_when_the_keychain_cannot_say_whether_one_is_stored() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(keychain::tests::Counting::default());
        // a local database asks for the seed; the turso token is left as it is
        let typed = "libsql://127.0.0.1:8080?tls=0\n\n";
        init_with(&store, dir.path(), typed)
            .await
            .expect("azctl init on a keychain that holds no seed");
        let seed = store
            .held("trial/jwt-seed")
            .expect("the seed is made when there is none");
        let writes = store.writes();

        store.lock_up(true);
        let r = init_with(&store, dir.path(), typed).await;
        let e =
            r.expect_err("N-2: a keychain that could not be read was taken for one without a seed");
        let said = format!("{e:#}");
        assert!(said.contains(keychain::tests::LOCKED), "{said}");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::FAILED,
            "{said}"
        );
        assert_eq!(
            store.held("trial/jwt-seed").as_deref(),
            Some(seed.as_str()),
            "N-2: the seed was written over"
        );
        assert_eq!(store.writes(), writes, "nothing was written");

        // it answers again: the seed is there and stays
        store.lock_up(false);
        init_with(&store, dir.path(), typed)
            .await
            .expect("azctl init again");
        assert_eq!(store.held("trial/jwt-seed").as_deref(), Some(seed.as_str()));
        assert_eq!(store.writes(), writes, "found, not made again");
    }

    /// N-2, the token master: the same read, the same overwrite, and every block secret sealed
    /// under the old master is then refused.
    #[tokio::test]
    async fn x_ar3_n2_init_makes_no_token_master_when_the_keychain_cannot_say_whether_one_is_stored(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(keychain::tests::Counting::default());
        // a database at Turso needs no seed: only the master is made
        let typed = "libsql://azlin-trial-acme.turso.io\n\n";
        init_with(&store, dir.path(), typed)
            .await
            .expect("azctl init on a keychain that holds no master");
        let master = store
            .held("trial/token-master")
            .expect("the master is made when there is none");
        let writes = store.writes();

        store.lock_up(true);
        let r = init_with(&store, dir.path(), typed).await;
        let e = r.expect_err(
            "N-2: a keychain that could not be read was taken for one without a master",
        );
        let said = format!("{e:#}");
        assert!(said.contains(keychain::tests::LOCKED), "{said}");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::FAILED,
            "{said}"
        );
        assert_eq!(
            store.held("trial/token-master").as_deref(),
            Some(master.as_str()),
            "N-2: the master was written over"
        );
        assert_eq!(store.writes(), writes, "nothing was written");

        store.lock_up(false);
        init_with(&store, dir.path(), typed)
            .await
            .expect("azctl init again");
        assert_eq!(
            store.held("trial/token-master").as_deref(),
            Some(master.as_str())
        );
        assert_eq!(store.writes(), writes, "found, not made again");
    }
}
