//! `azctl dns failover enable|disable|status` (D36, §7.12): the failover domain switched on and off,
//! planned first (`--dry-run`) like every command that changes something. On means: every node has
//! an A record `n<ID>.<failover domain>` at the domain's DNS provider, every block a certificate for the domain
//! (`tls_domain_certs`), and the signed `node_config` row `failover_domain` names it, so the
//! credential refresh lists the nodes' URLs there.

use azlin_proto::args;
use azlin_proto::control::{valid_domain, FAILOVER_DOMAIN_KEY};
use serde::Serialize;
use serde_json::json;

use super::cert::{self, CertState};
use super::config::CtlConfig;
use super::control::Ctl;
use super::out::{self, Action};
use super::providers::{self, Api, LbPlan};

/// What `dns failover status` shows, and what `enable` and `disable` plan from.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FailoverStatus {
    pub domain: String,
    /// The domain's DNS provider (its name in the environment; none: none keeps DNS records).
    pub dns_provider: Option<String>,
    /// The provider's `zone_id`: the domain's zone there.
    pub zone_id: Option<String>,
    /// Whether the provider's token is stored.
    pub dns_token: bool,
    /// The `node_config` value of `failover_domain` (none: no row; empty: off).
    pub node_config: Option<String>,
    /// Whether refreshes name the failover domain now (the row holds the domain).
    pub on: bool,
    /// The node records `lb sync` wants there, and how many the DNS provider has (none: not asked).
    pub records_wanted: usize,
    pub records_present: Option<usize>,
    /// Every block's failover certificate.
    pub certs: Vec<CertState>,
}

/// The steps of `enable`, in order, or why it cannot run. The records and the certificate come
/// first: a client told about the failover domain must find its names and a certificate there.
pub fn enable_steps(st: &FailoverStatus, env: &str) -> Result<Vec<String>, String> {
    let d = &st.domain;
    if !valid_domain(d) {
        return Err(format!(
            "{d:?} is not a domain: `azctl config set envs.{env}.failover_domain <domain>`"
        ));
    }
    let Some(provider) = &st.dns_provider else {
        return Err(format!(
            "no DNS provider for {d} in {env}: `azctl providers add <name> --type <type> --set \
             zone_id=<zone id> ...` with a type that keeps DNS records (`azctl providers types`)"
        ));
    };
    let Some(zone) = &st.zone_id else {
        return Err(format!(
            "no failover zone: `azctl providers set {provider} --set zone_id=<zone id>` (the \
             zone of {d} there)"
        ));
    };
    if !st.dns_token {
        return Err(format!(
            "no DNS token: `azctl providers set {provider} --set token=-` reads it from stdin"
        ));
    }
    let present = st
        .records_present
        .map(|n| n.to_string())
        .unwrap_or_else(|| "?".into());
    let mut steps = vec![format!(
        "{provider} zone {zone}: an A record n<ID>.{d} per node, TTL 1 day ({} wanted, {present} \
         there)",
        st.records_wanted
    )];
    let fresh = !st.certs.is_empty() && st.certs.iter().all(|c| !c.due);
    steps.push(if fresh {
        "the failover certificate: every block has a fresh one".to_string()
    } else {
        format!(
            "the failover certificate for *.{d}, {d}: DNS-01 at {provider}, into tls_domain_certs \
             for {} block(s)",
            st.certs.len()
        )
    });
    steps.push(if st.on {
        format!("node_config failover_domain = {d}: already on")
    } else {
        format!(
            "node_config failover_domain = {d}, signed: every credential refresh names \
             n<ID>.{d} (each node's failover_url, the end of the failover list)"
        )
    });
    Ok(steps)
}

/// The steps of `disable`: the refresh stops naming the domain; records and certificates stay.
pub fn disable_steps(st: &FailoverStatus) -> Vec<String> {
    if st.node_config.as_deref().is_none_or(str::is_empty) {
        return vec![format!(
            "the failover domain {} is already off: nothing to do",
            st.domain
        )];
    }
    vec![
        format!(
            "node_config failover_domain = \"\", signed: refreshes stop naming {}; a client keeps \
             what it has until its next refresh",
            st.domain
        ),
        "kept: the records at the DNS provider and the certificates (harmless; `enable` turns it on \
         again at once)"
            .to_string(),
    ]
}

/// `dns failover status`; `ask_dns`: count the records at the DNS provider (a call).
pub async fn status(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    ask_dns: bool,
) -> anyhow::Result<FailoverStatus> {
    let domain = providers::failover_domain(cfg, env);
    let provider = providers::failover_dns(cfg, env)?;
    let zone_id = provider
        .as_ref()
        .and_then(|p| p.field(providers::ZONE_FIELD));
    let dns_token = provider
        .as_ref()
        .and_then(|p| p.secret(cfg, "token"))
        .is_some_and(|t| !t.trim().is_empty());
    let node_config = ctl
        .rows(
            "select value from node_config where key = ?",
            args![FAILOVER_DOMAIN_KEY],
        )
        .await?
        .first()
        .and_then(|r| r.get("value").cloned());
    let on = node_config
        .as_deref()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case(&domain));
    let nodes = ctl.nodes(None).await?;
    let wanted = providers::node_records(&nodes, &cfg.domain(env));
    let records_present = match (&provider, &zone_id, dns_token && ask_dns) {
        (Some(p), Some(zone), true) => {
            let api = Api::new(cfg.clone(), env.to_string(), false);
            match providers::failover_records_present(&api, p, zone, &cfg.domain(env), &wanted)
                .await
            {
                Ok(n) => Some(n),
                Err(e) => {
                    say!("{}: {e}", p.name);
                    None
                }
            }
        }
        _ => None,
    };
    Ok(FailoverStatus {
        certs: cert::domain_states(ctl, &domain).await?,
        domain,
        dns_provider: provider.map(|p| p.name),
        zone_id,
        dns_token,
        node_config,
        on,
        records_wanted: wanted.len(),
        records_present,
    })
}

pub fn status_text(st: &FailoverStatus) -> String {
    let mut out = format!(
        "failover domain {} (D36): {}\n",
        st.domain,
        if st.on { "ON" } else { "off" }
    );
    out.push_str(&format!(
        "  DNS provider: {}\n  zone: {}\n  DNS token: {}\n",
        st.dns_provider
            .as_deref()
            .unwrap_or("none (`azctl providers add`)"),
        st.zone_id
            .as_deref()
            .unwrap_or("not set (the provider's zone_id)"),
        if st.dns_token {
            "set"
        } else {
            "not set (the provider's token)"
        }
    ));
    out.push_str(&format!(
        "  node records: {} wanted, {} there\n",
        st.records_wanted,
        st.records_present
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".into())
    ));
    for c in &st.certs {
        let line = match c.days_left {
            Some(days) => format!(
                "  {:<8} certificate, {days} days left{}\n",
                c.block,
                if c.due { ", renewal due" } else { "" }
            ),
            None => format!(
                "  {:<8} no certificate: `azctl cert issue --failover`\n",
                c.block
            ),
        };
        out.push_str(&line);
    }
    out
}

/// `dns failover enable`: the records, the certificate (when due), then the signed row. Its plan
/// names every address, and the person says yes to it: customers are sent there.
pub async fn enable(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
    yes: bool,
) -> anyhow::Result<Action> {
    let st = status(cfg, env, ctl, true).await?;
    let mut a = Action::new(
        "dns failover enable",
        dry_run,
        format!("Switch the failover domain {} on (D36)", st.domain),
    );
    a.steps = enable_steps(&st, env).map_err(|e| out::err(out::NOT_CONFIGURED, e))?;
    let domain = cfg.domain(env);
    let wanted = providers::node_records(&ctl.all_nodes(None).await?, &domain);
    a.steps.extend(
        wanted
            .iter()
            .map(|((name, typ), address)| format!("{typ} {name} -> {address}")),
    );
    a.details = json!(st);
    if dry_run {
        return Ok(a);
    }
    if !yes && !out::json() {
        for step in &a.steps {
            say!("{step}");
        }
    }
    anyhow::ensure!(
        super::config::confirm(&format!("switch {} on with these records?", st.domain), yes)?,
        "cancelled"
    );
    let Some((provider, zone)) = providers::failover_zone(cfg, env)? else {
        return Err(out::err(out::NOT_CONFIGURED, "no failover zone"));
    };
    let api = Api::new(cfg.clone(), env.to_string(), false);
    let mut plan = LbPlan {
        creates: vec![],
        updates: vec![],
        deletes: vec![],
    };
    providers::sync_failover_records(
        &api, &provider, &zone, &st.domain, &domain, &wanted, &mut plan,
    )
    .await?;
    let c = cert::issue(
        cfg,
        env,
        ctl,
        cert::IssueOpts {
            only_when_due: true,
            failover: true,
            ..Default::default()
        },
    )
    .await?;
    if !st.on {
        ctl.node_config_set(FAILOVER_DOMAIN_KEY, &st.domain).await?;
        if let Some(w) = ctl
            .log_done("ctl", "failover-enable", Some(&st.domain))
            .await
        {
            a.warnings.push(w);
        }
    }
    a.finish(json!({
        "on": true,
        "domain": st.domain,
        "records": {"created": plan.creates, "updated": plan.updates},
        "certificate": c.result,
    }));
    Ok(a)
}

/// `dns failover disable`: the signed row emptied; records and certificates stay.
pub async fn disable(
    cfg: &CtlConfig,
    env: &str,
    ctl: &Ctl,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let st = status(cfg, env, ctl, false).await?;
    let mut a = Action::new(
        "dns failover disable",
        dry_run,
        format!("Switch the failover domain {} off (D36)", st.domain),
    );
    a.steps = disable_steps(&st);
    a.details = json!(st);
    if dry_run {
        return Ok(a);
    }
    let was_on = st.node_config.as_deref().is_some_and(|v| !v.is_empty());
    if was_on {
        ctl.node_config_set(FAILOVER_DOMAIN_KEY, "").await?;
        if let Some(w) = ctl
            .log_done("ctl", "failover-disable", Some(&st.domain))
            .await
        {
            a.warnings.push(w);
        }
    }
    a.finish(json!({ "on": false, "domain": st.domain, "changed": was_on }));
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> FailoverStatus {
        FailoverStatus {
            domain: "azlin-dns-failover.com".into(),
            dns_provider: Some("dns1".into()),
            zone_id: Some("fz1".into()),
            dns_token: true,
            node_config: None,
            on: false,
            records_wanted: 3,
            records_present: Some(0),
            certs: vec![CertState {
                block: "b1".into(),
                not_before: None,
                not_after: None,
                days_left: None,
                due: true,
                own: false,
            }],
        }
    }

    fn position(steps: &[String], needle: &str) -> usize {
        steps
            .iter()
            .position(|s| s.contains(needle))
            .unwrap_or_else(|| panic!("no step with {needle}: {steps:#?}"))
    }

    #[test]
    fn enabling_puts_the_records_and_the_certificate_in_place_before_clients_are_told() {
        let steps = enable_steps(&status(), "trial").unwrap();
        let records = position(&steps, "A record");
        let cert = position(&steps, "certificate");
        let told = position(&steps, "node_config failover_domain");
        assert!(records < cert && cert < told, "{steps:#?}");
        assert!(steps[told].contains("azlin-dns-failover.com"), "{steps:#?}");
    }

    #[test]
    fn enabling_without_the_provider_the_zone_or_the_token_says_what_to_set() {
        let mut st = status();
        st.dns_provider = None;
        let e = enable_steps(&st, "trial").unwrap_err();
        assert!(e.contains("azctl providers add"), "{e}");
        let mut st = status();
        st.zone_id = None;
        let e = enable_steps(&st, "trial").unwrap_err();
        assert!(e.contains("azctl providers set dns1 --set zone_id="), "{e}");
        let mut st = status();
        st.dns_token = false;
        let e = enable_steps(&st, "trial").unwrap_err();
        assert!(e.contains("azctl providers set dns1 --set token=-"), "{e}");
        let mut st = status();
        st.domain = "not a domain".into();
        assert!(enable_steps(&st, "trial").is_err());
    }

    #[test]
    fn enabling_what_is_already_in_place_says_so_and_asks_for_nothing_new() {
        let mut st = status();
        st.records_present = Some(3);
        st.certs[0].not_after = Some(2_000_000_000);
        st.certs[0].due = false;
        st.on = true;
        st.node_config = Some("azlin-dns-failover.com".into());
        let steps = enable_steps(&st, "trial").unwrap();
        assert!(
            steps[position(&steps, "certificate")].contains("fresh"),
            "{steps:#?}"
        );
        assert!(
            steps[position(&steps, "node_config failover_domain")].contains("already on"),
            "{steps:#?}"
        );
    }

    #[test]
    fn disabling_stops_the_refresh_naming_the_domain_and_keeps_records_and_certificates() {
        let mut st = status();
        st.on = true;
        st.node_config = Some("azlin-dns-failover.com".into());
        let steps = disable_steps(&st);
        assert!(
            steps
                .first()
                .is_some_and(|s| s.contains("node_config failover_domain = \"\"")),
            "{steps:#?}"
        );
        assert!(steps.iter().any(|s| s.contains("kept")), "{steps:#?}");
        let off = disable_steps(&status());
        assert!(off.iter().any(|s| s.contains("already off")), "{off:#?}");
    }

    // ---- C1-TS8: `enable` and `disable` themselves, on a database ---------------------------------

    /// `f` with the stand-in database (the control schema applied), the token master in the
    /// environment and no provider configured.
    fn with_ctl<F, Fut>(f: F)
    where
        F: FnOnce(CtlConfig, Ctl) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let dir = tempfile::tempdir().unwrap();
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
        super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
            ctl.apply_schema().await.unwrap();
            f(CtlConfig::default(), ctl).await
        });
    }

    async fn failover_row(ctl: &Ctl) -> Option<String> {
        ctl.rows(
            "select value from node_config where key = ?",
            args![FAILOVER_DOMAIN_KEY],
        )
        .await
        .unwrap()
        .first()
        .and_then(|r| r.get("value").cloned())
    }

    /// REVIEW28 C1-TS8: the old test read the order of `enable_steps`' sentences; `enable` itself ran
    /// nowhere. The signed row that tells clients about the domain is the LAST step, so it is
    /// written only after the records and the certificate: here the environment has no DNS provider
    /// (the records cannot be made), `enable` refuses, says what to set, and tells no client.
    #[test]
    fn c1_ts8_enable_refuses_without_a_provider_and_tells_no_client() {
        with_ctl(|cfg, ctl| async move {
            let e = enable(&cfg, "trial", &ctl, false, false)
                .await
                .expect_err("no DNS provider for the failover domain");
            assert_eq!(out::kind_of(&e), out::NOT_CONFIGURED, "{e:#}");
            assert!(format!("{e:#}").contains("azctl providers add"), "{e:#}");
            assert_eq!(
                failover_row(&ctl).await,
                None,
                "clients were told about a domain with no records"
            );
            let logged = ctl
                .rows(
                    "select count(*) as n from rollout_log where action = 'failover-enable'",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(logged[0]["n"], "0");
        });
    }

    /// `disable` clears the signed row (empty) and logs it; a second `disable` changes nothing.
    #[test]
    fn c1_ts8_disable_clears_the_signed_row_once() {
        with_ctl(|cfg, ctl| async move {
            ctl.node_config_set(FAILOVER_DOMAIN_KEY, "azlin-dns-failover.com")
                .await
                .unwrap();
            let a = disable(&cfg, "trial", &ctl, false).await.expect("disabled");
            assert_eq!(a.result["changed"], true, "{:?}", a.result);
            assert_eq!(failover_row(&ctl).await.as_deref(), Some(""));
            let again = disable(&cfg, "trial", &ctl, false).await.expect("again");
            assert_eq!(again.result["changed"], false, "{:?}", again.result);
            let logged = ctl
                .rows(
                    "select count(*) as n from rollout_log where action = 'failover-disable'",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(logged[0]["n"], "1", "one switch, one row");
            // a plan changes nothing
            ctl.node_config_set(FAILOVER_DOMAIN_KEY, "azlin-dns-failover.com")
                .await
                .unwrap();
            let plan = disable(&cfg, "trial", &ctl, true).await.expect("a plan");
            assert!(plan.dry_run);
            assert_eq!(
                failover_row(&ctl).await.as_deref(),
                Some("azlin-dns-failover.com")
            );
        });
    }
}
