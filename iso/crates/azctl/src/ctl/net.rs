//! `azctl net`: DNS and reachability from the operator's side. Every block and node name of the
//! environment's domain is checked three ways - what Turso says its addresses are, what the
//! Cloudflare zone holds (the records `lb sync` manages), what the system resolver answers - and
//! every node IP's reverse DNS through a public resolver (DNS over HTTPS). Then each node: an ICMP
//! ping (the system's `ping`), a TCP connect to its S3 port, `GET /health` on its public URL and on
//! its admin port; and each block endpoint (the load balancer): a TCP connect and `/health`. Every
//! probe is timed. The dev environment's nodes are addressed by IP, so it has no names to check.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use super::ops::Ops;
use super::providers::{cf_list, Api};
use super::secrets;

/// One probe: whether it answered and in how many ms.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub ok: bool,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

/// An HTTP probe: also the status it answered with.
#[derive(Debug, Clone, Serialize)]
pub struct HttpProbe {
    pub ok: bool,
    pub status: Option<u16>,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NameCheck {
    pub name: String,
    /// `node` | `block`.
    pub kind: String,
    pub block: String,
    pub node: Option<String>,
    /// The addresses Turso has for it (for a block: its nodes').
    pub expected: Vec<String>,
    /// The Cloudflare zone's records for it; `None` where no zone is configured.
    pub cloudflare: Option<CloudflareRecords>,
    pub resolver: Resolved,
    pub ok: bool,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudflareRecords {
    pub records: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub addrs: Vec<String>,
    pub ms: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReverseCheck {
    pub ip: String,
    pub expected: String,
    pub ptr: Vec<String>,
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeProbe {
    pub name: String,
    pub block: String,
    pub public_url: String,
    pub host: String,
    pub port: u16,
    /// `None` with `--no-ping`, or where no `ping` program exists.
    pub ping: Option<Probe>,
    pub tcp: Probe,
    pub health: HttpProbe,
    pub admin: HttpProbe,
}

#[derive(Debug, Clone, Serialize)]
pub struct EndpointProbe {
    pub block: String,
    pub url: String,
    pub tcp: Probe,
    pub health: HttpProbe,
}

#[derive(Debug, Clone, Serialize)]
pub struct NetDoc {
    pub domain: String,
    pub names: Vec<NameCheck>,
    pub reverse: Vec<ReverseCheck>,
    pub nodes: Vec<NodeProbe>,
    pub endpoints: Vec<EndpointProbe>,
    /// Every name, reverse record, TCP connect and health check is ok (a ping may be filtered).
    pub ok: bool,
}

pub struct NetOpts {
    pub node: Option<String>,
    pub no_ping: bool,
    pub no_dns: bool,
}

// ---- the pure parts ----------------------------------------------------------------------------------

/// The round trip of a `ping -c 1` answer, ms (`time=0.045 ms` on macOS and Linux).
pub fn ping_ms(output: &str) -> Option<f64> {
    let i = output.find("time=")? + "time=".len();
    let rest = &output[i..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The host and port of an `http://` / `https://` URL (the scheme's port when it names none).
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let default = match scheme {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    if let Some(v6) = authority.strip_prefix('[') {
        let (host, after) = v6.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default,
        };
        return Some((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((authority.to_string(), default)),
    }
}

/// The name a reverse (PTR) lookup of `ip` asks for; `None` for something that is not an IP.
pub fn arpa_name(ip: &str) -> Option<String> {
    match ip.parse::<IpAddr>().ok()? {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            Some(format!("{}.{}.{}.{}.in-addr.arpa", o[3], o[2], o[1], o[0]))
        }
        IpAddr::V6(v6) => {
            let mut nibbles = Vec::with_capacity(32);
            for b in v6.octets().iter().rev() {
                nibbles.push(format!("{:x}", b & 0xf));
                nibbles.push(format!("{:x}", b >> 4));
            }
            Some(format!("{}.ip6.arpa", nibbles.join(".")))
        }
    }
}

/// Whether `ip` is reachable from the internet (not loopback, private, link-local, shared,
/// documentation or unspecified): only those have public reverse DNS.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || (o[0] == 100 && (o[1] & 0xc0) == 64))
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8))
        }
    }
}

/// The records of type `rtype` in a DNS-over-HTTPS JSON answer, without the trailing dot.
pub fn doh_answers(v: &Value, rtype: u16) -> Vec<String> {
    v["Answer"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|r| r["type"].as_u64() == Some(u64::from(rtype)))
                .filter_map(|r| r["data"].as_str())
                .map(|d| d.trim_end_matches('.').to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn sorted(v: &[String]) -> Vec<String> {
    let mut v = v.to_vec();
    v.sort();
    v.dedup();
    v
}

/// A node name against what Turso says: the system resolver and the Cloudflare zone (when it was
/// asked) must answer exactly the expected addresses.
pub fn name_check(
    expected: &[String],
    cloudflare: Option<&[String]>,
    resolver: &[String],
) -> (bool, Vec<String>) {
    let want = sorted(expected);
    let mut problems = Vec::new();
    if resolver.is_empty() {
        problems.push("the system resolver has no address for it".to_string());
    } else if sorted(resolver) != want {
        problems.push(format!(
            "the system resolver answers {} instead of {}",
            resolver.join(", "),
            want.join(", ")
        ));
    }
    if let Some(cf) = cloudflare {
        if sorted(cf) != want {
            problems.push(format!(
                "Cloudflare's records say {} instead of {}",
                if cf.is_empty() {
                    "nothing".to_string()
                } else {
                    cf.join(", ")
                },
                want.join(", ")
            ));
        }
    }
    (problems.is_empty(), problems)
}

/// A block name (Cloudflare's DNS-only load balancer answers one healthy node at a time): the
/// resolver's answer must be some of the block's node addresses.
fn lb_name_check(expected: &[String], resolver: &[String]) -> (bool, Vec<String>) {
    if resolver.is_empty() {
        return (
            false,
            vec!["the system resolver has no address for it".to_string()],
        );
    }
    let stray: Vec<&String> = resolver.iter().filter(|a| !expected.contains(a)).collect();
    if stray.is_empty() {
        (true, Vec::new())
    } else {
        (
            false,
            vec![format!(
                "the resolver answers {} which is no node of the block",
                stray
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )],
        )
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

// ---- the probes ------------------------------------------------------------------------------------------

async fn tcp_probe(host: &str, port: u16) -> Probe {
    let t = Instant::now();
    match tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    {
        Ok(Ok(_)) => Probe {
            ok: true,
            ms: Some(ms(t)),
            error: None,
        },
        Ok(Err(e)) => Probe {
            ok: false,
            ms: None,
            error: Some(e.to_string()),
        },
        Err(_) => Probe {
            ok: false,
            ms: None,
            error: Some("no answer within 3 s".into()),
        },
    }
}

async fn http_probe(http: &reqwest::Client, url: &str) -> HttpProbe {
    let t = Instant::now();
    match http.get(url).timeout(Duration::from_secs(5)).send().await {
        Ok(r) => {
            let st = r.status();
            HttpProbe {
                ok: st.is_success(),
                status: Some(st.as_u16()),
                ms: Some(ms(t)),
                error: (!st.is_success()).then(|| st.canonical_reason().unwrap_or("").to_string()),
            }
        }
        Err(e) => HttpProbe {
            ok: false,
            status: None,
            ms: None,
            error: Some(e.to_string()),
        },
    }
}

/// One ICMP echo through the system's `ping`; `None` when there is no `ping` program.
async fn ping_probe(host: &str) -> Option<Probe> {
    use azlin_run_program::{End, Program, Time, Why, SYSTEM};
    let wait = if cfg!(target_os = "macos") {
        "-t"
    } else {
        "-w"
    };
    let words = ["-c", "1", wait, "2", host];
    let four_seconds = Time::AtMost(Duration::from_secs(4));
    let ping = crate::ctx::program(Program::on_path("ping"), words, &[SYSTEM], four_seconds);
    let failed = |why: String| {
        Some(Probe {
            ok: false,
            ms: None,
            error: Some(why),
        })
    };
    let t = Instant::now();
    let ran = match tokio::task::spawn_blocking(move || crate::ctx::wait(ping)).await {
        Ok(Ok(ran)) => ran,
        Ok(Err(e)) if e.why == Why::NoSuchProgram => return None,
        Ok(Err(e)) => return failed(e.to_string()),
        Err(e) => return failed(e.to_string()),
    };
    if let End::OverTime(_) = ran.end {
        return failed("no answer within 4 s".into());
    }
    let text = ran.out.text();
    Some(if ran.went_well() {
        Probe {
            ok: true,
            ms: ping_ms(&text).or(Some(ms(t))),
            error: None,
        }
    } else {
        Probe {
            ok: false,
            ms: None,
            error: Some(
                text.lines()
                    .last()
                    .unwrap_or("no echo reply")
                    .trim()
                    .to_string(),
            ),
        }
    })
}

async fn resolve(name: &str) -> Resolved {
    let t = Instant::now();
    match tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((name, 443))).await {
        Ok(Ok(addrs)) => {
            let mut v: Vec<String> = addrs.map(|a| a.ip().to_string()).collect();
            v.sort();
            v.dedup();
            Resolved {
                addrs: v,
                ms: Some(ms(t)),
                error: None,
            }
        }
        Ok(Err(e)) => Resolved {
            addrs: Vec::new(),
            ms: None,
            error: Some(e.to_string()),
        },
        Err(_) => Resolved {
            addrs: Vec::new(),
            ms: None,
            error: Some("no answer within 5 s".into()),
        },
    }
}

/// The PTR records of `ip` through a public resolver (Cloudflare's DNS over HTTPS).
async fn reverse(http: &reqwest::Client, ip: &str) -> Result<Vec<String>, String> {
    let name = arpa_name(ip).ok_or_else(|| format!("{ip} is not an IP"))?;
    let r = http
        .get("https://cloudflare-dns.com/dns-query")
        .query(&[("name", name.as_str()), ("type", "PTR")])
        .header("accept", "application/dns-json")
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let v: Value = azinit::util::http::json_capped(r, azinit::util::http::ANSWER_MAX)
        .await
        .map_err(|e| e.to_string())?;
    Ok(doh_answers(&v, 12))
}

/// The Cloudflare zone's A / AAAA records by name, when a zone is configured; `Err` when it could
/// not be read.
async fn cloudflare_records(
    ops: &Ops,
) -> Option<Result<std::collections::BTreeMap<String, Vec<String>>, String>> {
    let zone = secrets::provider(&ops.cfg, &ops.env, "cloudflare", "zone_id").or_else(|| {
        ops.cfg
            .envs
            .get(&ops.env)
            .and_then(|e| e.cloudflare_zone.clone())
    })?;
    // a plan's transport: reads go to the live API (or the stand-in), nothing is written; the
    // zone's records to the last page (REVIEW28 WO-10 / L5: a name past the first looked missing)
    let api = Api::new(ops.cfg.clone(), ops.env.clone(), true);
    let answer = cf_list(&api, &format!("/zones/{zone}/dns_records?per_page=500")).await;
    Some(match answer {
        Ok(records) => {
            let mut by_name: std::collections::BTreeMap<String, Vec<String>> = Default::default();
            for r in records {
                if matches!(r["type"].as_str(), Some("A") | Some("AAAA")) {
                    by_name
                        .entry(r["name"].as_str().unwrap_or("").to_string())
                        .or_default()
                        .push(r["content"].as_str().unwrap_or("").to_string());
                }
            }
            Ok(by_name)
        }
        Err(e) => Err(format!("{e:#}")),
    })
}

// ---- the command -----------------------------------------------------------------------------------------

pub async fn report(ops: &Ops, o: &NetOpts) -> anyhow::Result<NetDoc> {
    let (blocks, nodes, _) = ops.fleet().await?;
    if let Some(n) = &o.node {
        if !nodes.iter().any(|x| &x.name == n) {
            return Err(super::out::err(
                super::out::NOT_FOUND,
                format!("no node {n}"),
            ));
        }
    }
    let nodes: Vec<_> = nodes
        .into_iter()
        .filter(|n| o.node.as_ref().map(|x| x == &n.name).unwrap_or(true))
        .collect();
    let block_name = |id: i64| {
        blocks
            .iter()
            .find(|b| b.id == id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    };
    let domain = ops.cfg.domain(&ops.env);
    let mut names = Vec::new();
    let mut reverse_checks = Vec::new();
    if !super::env::Env::of(&ops.env).is_dev() && !o.no_dns {
        let cf = cloudflare_records(ops).await;
        if o.node.is_none() {
            for b in &blocks {
                let expected: Vec<String> = nodes
                    .iter()
                    .filter(|n| n.block_id == b.id)
                    .flat_map(|n| n.ipv4.iter().chain(n.ipv6.iter()).cloned())
                    .collect();
                let name = format!("{}.{domain}", b.name);
                let resolver = resolve(&name).await;
                let (ok, problems) = lb_name_check(&expected, &resolver.addrs);
                names.push(NameCheck {
                    name,
                    kind: "block".into(),
                    block: b.name.clone(),
                    node: None,
                    expected,
                    cloudflare: None,
                    resolver,
                    ok,
                    problems,
                });
            }
        }
        for n in &nodes {
            let expected: Vec<String> = n.ipv4.iter().chain(n.ipv6.iter()).cloned().collect();
            let name = format!("{}.{domain}", n.name);
            let resolver = resolve(&name).await;
            let cloudflare = cf.as_ref().map(|r| match r {
                Ok(by_name) => CloudflareRecords {
                    records: by_name.get(&name).cloned().unwrap_or_default(),
                    error: None,
                },
                Err(e) => CloudflareRecords {
                    records: Vec::new(),
                    error: Some(e.clone()),
                },
            });
            let cf_records = cloudflare
                .as_ref()
                .filter(|c| c.error.is_none())
                .map(|c| c.records.as_slice());
            let (ok, problems) = name_check(&expected, cf_records, &resolver.addrs);
            names.push(NameCheck {
                name,
                kind: "node".into(),
                block: block_name(n.block_id),
                node: Some(n.name.clone()),
                expected,
                cloudflare,
                resolver,
                ok,
                problems,
            });
            for ip in n.ipv4.iter().chain(n.ipv6.iter()) {
                let Ok(addr) = ip.parse::<IpAddr>() else {
                    continue;
                };
                if !is_public(addr) {
                    continue;
                }
                let want = format!("{}.{domain}", n.name);
                let (ptr, error) = match reverse(&ops.http, ip).await {
                    Ok(p) => (p, None),
                    Err(e) => (Vec::new(), Some(e)),
                };
                reverse_checks.push(ReverseCheck {
                    ip: ip.clone(),
                    ok: ptr.iter().any(|p| p == &want),
                    expected: want,
                    ptr,
                    error,
                });
            }
        }
    }
    let mut probes = Vec::new();
    for n in &nodes {
        let (host, port) = host_port(&n.public_url).unwrap_or_else(|| (n.public_url.clone(), 0));
        let ping = if o.no_ping {
            None
        } else {
            ping_probe(&host).await
        };
        probes.push(NodeProbe {
            name: n.name.clone(),
            block: block_name(n.block_id),
            public_url: n.public_url.clone(),
            tcp: tcp_probe(&host, port).await,
            health: http_probe(
                &ops.http,
                &format!("{}/health", n.public_url.trim_end_matches('/')),
            )
            .await,
            // over the admin port's TLS, the node's key from its row (no token is sent)
            admin: match super::ops::AdminEndpoint::new(ops.admin_url(n), &n.sign_pubkey) {
                Ok(ep) => http_probe(ep.client(), &format!("{}/health", ep.url)).await,
                Err(e) => HttpProbe {
                    ok: false,
                    status: None,
                    ms: None,
                    error: Some(e),
                },
            },
            host,
            port,
            ping,
        });
    }
    let mut endpoints = Vec::new();
    if o.node.is_none() {
        for b in &blocks {
            let (host, port) = host_port(&b.endpoint).unwrap_or_else(|| (b.endpoint.clone(), 0));
            endpoints.push(EndpointProbe {
                block: b.name.clone(),
                url: b.endpoint.clone(),
                tcp: tcp_probe(&host, port).await,
                health: http_probe(
                    &ops.http,
                    &format!("{}/health", b.endpoint.trim_end_matches('/')),
                )
                .await,
            });
        }
    }
    let ok = names.iter().all(|n| n.ok)
        && reverse_checks.iter().all(|r| r.ok)
        && probes.iter().all(|p| p.tcp.ok && p.health.ok && p.admin.ok)
        && endpoints.iter().all(|e| e.tcp.ok && e.health.ok);
    Ok(NetDoc {
        domain,
        names,
        reverse: reverse_checks,
        nodes: probes,
        endpoints,
        ok,
    })
}

pub fn text(d: &NetDoc) -> String {
    let probe = |p: &Probe| {
        if p.ok {
            p.ms.map(|m| format!("{m:.1} ms"))
                .unwrap_or_else(|| "ok".into())
        } else {
            format!("FAILED ({})", p.error.clone().unwrap_or_default())
        }
    };
    let http = |p: &HttpProbe| match (p.ok, p.status) {
        (true, Some(s)) => format!("{s} in {:.1} ms", p.ms.unwrap_or(0.0)),
        (_, Some(s)) => format!("FAILED {s}"),
        _ => format!("FAILED ({})", p.error.clone().unwrap_or_default()),
    };
    let mut out = String::new();
    if !d.names.is_empty() {
        out.push_str(&format!("names under {}:\n", d.domain));
    }
    for n in &d.names {
        out.push_str(&format!(
            "  {:<32} {:<5} resolver {} ({}){}\n",
            n.name,
            if n.ok { "ok" } else { "WRONG" },
            n.resolver.addrs.join(","),
            n.resolver
                .ms
                .map(|m| format!("{m:.1} ms"))
                .unwrap_or_else(|| n.resolver.error.clone().unwrap_or_default()),
            if n.problems.is_empty() {
                String::new()
            } else {
                format!("  {}", n.problems.join("; "))
            }
        ));
    }
    for r in &d.reverse {
        out.push_str(&format!(
            "  PTR {:<16} {:<5} {}{}\n",
            r.ip,
            if r.ok { "ok" } else { "WRONG" },
            if r.ptr.is_empty() {
                "(none)".to_string()
            } else {
                r.ptr.join(",")
            },
            r.error
                .as_ref()
                .map(|e| format!("  ({e})"))
                .unwrap_or_default()
        ));
    }
    out.push_str("nodes:\n");
    for n in &d.nodes {
        out.push_str(&format!(
            "  {:<6} {:<4} {}:{}  ping {}  tcp {}  health {}  admin {}\n",
            n.name,
            n.block,
            n.host,
            n.port,
            n.ping.as_ref().map(probe).unwrap_or_else(|| "-".into()),
            probe(&n.tcp),
            http(&n.health),
            http(&n.admin)
        ));
    }
    for e in &d.endpoints {
        out.push_str(&format!(
            "endpoint {:<4} {}  tcp {}  health {}\n",
            e.block,
            e.url,
            probe(&e.tcp),
            http(&e.health)
        ));
    }
    out.push_str(if d.ok {
        "ok\n"
    } else {
        "PROBLEMS: see the lines above\n"
    });
    out
}
