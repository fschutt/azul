//! Tests for AzWorkspace's workspace management model and administrative screens:
//! Overview monitoring, Servers installation, Domains & DNS (DomainConnect + DKIM / SPF / DMARC),
//! Links & ShareDot Pages (`Link` vs `AzPageProxy`), Company WASM CI Runners & per-runner secret
//! visibility, Teams / Groups / Space permissions, and JSON persistence.

use std::path::PathBuf;

use azul::prelude::RefAny;
use azul_appkit::azlin_config::AzlinConfig;
use azul_storage::testing::TempDir;

use crate::{
    admin_model::{
        DmarcPolicy, DnsProvider, MailServerMode, PageMode, SecretVisibility, SpacePermission,
        StorageMode, WorkspaceAdmin,
    },
    console, has_id,
    model::StorageAnswer,
    Manager, Screen, SCREENS,
};

fn test_manager(screen: Screen) -> Manager {
    let (config, _) = AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(PathBuf::from("/tmp/azlin-admin-test/config.json"), config.updates);
    m.apps = crate::model::sample_installed(1_800_000_000);
    m.screen = screen;
    m
}

#[test]
fn all_management_screens_are_listed_in_cli_switches() {
    for expected in [
        "auto", "wizard", "overview", "apps", "settings", "servers", "domains", "pages",
        "runners", "team",
    ] {
        assert!(SCREENS.contains(&expected), "missing --screen {expected}");
    }
}

#[test]
fn sidebar_and_existing_apps_update_ids_are_preserved_in_console_shell() {
    let _words = crate::l10n::in_english();
    let m = test_manager(Screen::Apps);
    let dom = console::shell(&m, &RefAny::new(0u8));
    for nav_id in [
        "workspace-nav",
        "workspace-nav-overview",
        "workspace-nav-apps",
        "workspace-nav-servers",
        "workspace-nav-domains",
        "workspace-nav-pages",
        "workspace-nav-runners",
        "workspace-nav-team",
    ] {
        assert!(has_id(&dom, nav_id), "missing sidebar item {nav_id}");
    }
    // Existing E2E IDs for app update management must remain untouched.
    for app_id in [
        "workspace-check",
        "workspace-update-all",
        "workspace-settings-open",
        "workspace-table",
    ] {
        assert!(has_id(&dom, app_id), "missing existing apps control {app_id}");
    }
}

#[test]
fn each_management_screen_renders_its_controls_and_tables() {
    let _words = crate::l10n::in_english();
    let checks: &[(Screen, &[&str])] = &[
        (
            Screen::Overview,
            &[
                "workspace-overview",
                "workspace-overview-check",
                "workspace-alerts-list",
                "workspace-jump-servers",
                "workspace-jump-domains",
                "workspace-jump-pages",
                "workspace-jump-runners",
                "workspace-jump-team",
            ],
        ),
        (
            Screen::Servers,
            &[
                "workspace-servers",
                "workspace-servers-storage-mode",
                "workspace-servers-storage-tier",
                "workspace-servers-mail-mode",
                "workspace-servers-mail-host",
                "workspace-server-install",
                "workspace-server-test-mail",
                "workspace-proxy-table",
                "workspace-proxy-add",
            ],
        ),
        (
            Screen::Domains,
            &[
                "workspace-domains",
                "workspace-dns-provider",
                "workspace-domain-input",
                "workspace-domain-add",
                "workspace-domainconnect-apply",
                "workspace-dns-verify",
                "workspace-dkim-rotate",
                "workspace-spf-strict",
                "workspace-dmarc-policy",
                "workspace-mta-sts",
                "workspace-dns-records",
            ],
        ),
        (
            Screen::Pages,
            &[
                "workspace-pages",
                "workspace-pages-blind",
                "workspace-page-path-input",
                "workspace-page-domain-input",
                "workspace-page-publish",
                "workspace-pages-table",
                "workspace-page-mode-0",
                "workspace-page-toggle-0",
            ],
        ),
        (
            Screen::Runners,
            &[
                "workspace-runners",
                "workspace-runners-own-first",
                "workspace-runners-phone-policy",
                "workspace-runners-agent-leases",
                "workspace-runners-confidential",
                "workspace-runners-table",
                "workspace-runner-secrets-0",
                "workspace-secrets-table",
                "workspace-secret-add",
            ],
        ),
        (
            Screen::Team,
            &[
                "workspace-team",
                "workspace-team-sso",
                "workspace-team-device-approval",
                "workspace-team-browser",
                "workspace-team-invite-email",
                "workspace-team-invite-role",
                "workspace-team-invite-send",
                "workspace-members-table",
                "workspace-spaces-table",
                "workspace-space-perm-0",
            ],
        ),
    ];

    for (screen, ids) in checks {
        let m = test_manager(*screen);
        let dom = console::shell(&m, &RefAny::new(0u8));
        for id in *ids {
            assert!(
                has_id(&dom, id),
                "screen {:?} is missing expected DOM id `{id}`",
                screen
            );
        }
    }
}

#[test]
fn domainconnect_dkim_spf_dmarc_and_sharedot_cname_records_update_cleanly() {
    let mut admin = WorkspaceAdmin::sample();
    admin.dns.provider = DnsProvider::Manual;
    admin.dns.domain_connect_ready = false;
    admin.dns.dmarc_policy = DmarcPolicy::Quarantine;
    admin.servers.mail_mode = MailServerMode::CloudflareWorker;
    admin.rebuild_dns_records();

    assert!(admin.dns.records.iter().all(|r| !r.verified));
    assert!(admin
        .dns
        .records
        .iter()
        .any(|r| r.kind == "MX" && r.value.contains("cloudflare.net")));
    assert!(admin
        .dns
        .records
        .iter()
        .any(|r| r.host.starts_with("_dmarc.") && r.value.contains("p=quarantine")));

    admin.apply_domain_connect();
    assert_eq!(admin.dns.provider, DnsProvider::DomainConnect);
    assert!(admin.dns.domain_connect_ready);
    assert!(admin.dns.records.iter().all(|r| r.verified));

    let old_selector = admin.dns.dkim_selector.clone();
    admin.rotate_dkim();
    assert_ne!(admin.dns.dkim_selector, old_selector);
    assert!(admin
        .dns
        .records
        .iter()
        .any(|r| r.host.starts_with(&format!("{}._domainkey.", admin.dns.dkim_selector))));

    admin
        .add_page_deployment("/Pages/changelog.sdt", "releases.northwind.example")
        .expect("valid .sdt deployment");
    assert!(admin
        .dns
        .records
        .iter()
        .any(|r| r.kind == "CNAME" && r.host == "releases.northwind.example"));
    assert_eq!(
        admin.pages.deployments.last().unwrap().mode,
        PageMode::CustomDomainProxy
    );
}

#[test]
fn runner_secret_scoping_team_invites_and_persistence_round_trip() {
    let dir = TempDir::new("azworkspace-admin-persist");
    let mut admin = WorkspaceAdmin::load_or_default(
        dir.path(),
        &StorageAnswer {
            server: Some("https://storage.company.example".to_string()),
            team_drive: Some("eng-team".to_string()),
        },
    );
    assert_eq!(admin.servers.storage_mode, StorageMode::SelfHosted);

    // Untrusted PR runners default to `None`, while own cluster runners can be scoped or attested.
    assert!(admin
        .runners
        .runners
        .iter()
        .any(|r| r.secret_policy == SecretVisibility::None));
    assert!(admin
        .runners
        .runners
        .iter()
        .any(|r| r.secret_policy == SecretVisibility::OwnAndAttested));

    admin
        .add_secret_scope("cargo-registry-token", "release")
        .expect("valid secret name");
    assert!(admin
        .runners
        .secrets
        .iter()
        .any(|s| s.name == "CARGO_REGISTRY_TOKEN" && s.scope == "release"));

    admin
        .invite_member("nina@northwind.example")
        .expect("valid email");
    assert!(admin
        .team
        .members
        .iter()
        .any(|m| m.email == "nina@northwind.example" && m.pending_device));
    admin.team.spaces[0].permission = SpacePermission::ManageAndLinks;

    admin.save(dir.path()).expect("saves workspace-admin.json");
    let reloaded = WorkspaceAdmin::load_or_default(dir.path(), &StorageAnswer::default());
    assert_eq!(reloaded, admin);
}
