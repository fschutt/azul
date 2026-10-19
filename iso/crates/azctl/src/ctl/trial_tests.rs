//! The pure parts of TRIAL17 (the first SX65, iso/docs/RUNBOOKS.md): the boot disk and its data
//! partition, the provisioning script's environment, the TLS of a provisioned node and where its
//! health is probed before DNS, where a release's image comes from and the release rows that
//! `node provision` finds. No Turso, no network.

use azlin_proto::node_toml::Tls;
use azlin_proto::release::SumEntry;

use super::fleet::{self, BootDisk, ImageSource, Server};
use super::{providers, release, secrets};

fn robot() -> Server {
    Server::Robot("2345003".into())
}

fn cloud() -> Server {
    Server::Cloud(42)
}

// ---- the boot disk ------------------------------------------------------------------------------

#[test]
fn a_robot_server_needs_its_boot_disk_named_and_never_gets_sda_by_default() {
    let err = fleet::boot_disk(&robot(), None, false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("--boot-disk"), "{err}");
    let b = fleet::boot_disk(&robot(), Some("/dev/sdb"), false).unwrap();
    assert_eq!(b.device, "/dev/sdb");
    assert!(
        b.data,
        "an SX65-2's boot disk is a 16 TB HDD: the rest of it holds data"
    );
    let by_id = "/dev/disk/by-id/ata-TOSHIBA_MG08ACA16TE_X0A0A0A0A";
    let b = fleet::boot_disk(&robot(), Some(by_id), true).unwrap();
    assert_eq!((b.device.as_str(), b.data), (by_id, false));
    assert!(
        fleet::boot_disk(&robot(), Some("sdb"), false).is_err(),
        "a /dev path"
    );
}

#[test]
fn a_cloud_server_boots_from_its_one_disk_without_a_data_partition() {
    let b = fleet::boot_disk(&cloud(), None, false).unwrap();
    assert_eq!(
        b,
        BootDisk {
            device: "/dev/sda".into(),
            data: false
        }
    );
    assert_eq!(fleet::default_data_disks(&cloud(), &b), vec!["/dev/sdb"]);
}

#[test]
fn the_data_disks_are_the_four_sata_disks_except_the_boot_disk() {
    let b = fleet::boot_disk(&robot(), Some("/dev/sdb"), false).unwrap();
    assert_eq!(
        fleet::default_data_disks(&robot(), &b),
        vec!["/dev/sda", "/dev/sdc", "/dev/sdd"]
    );
    let named: Vec<String> = vec!["/dev/sda".into(), "/dev/sdb".into()];
    let err = fleet::check_disks(&b, &named).unwrap_err().to_string();
    assert!(
        err.contains("/dev/sdb"),
        "the boot disk is not a data disk: {err}"
    );
    let fine: Vec<String> = vec!["/dev/sda".into(), "/dev/sdc".into()];
    assert!(fleet::check_disks(&b, &fine).is_ok());
}

#[test]
fn the_script_is_told_the_boot_disk_the_data_partition_and_the_images_hash() {
    let b = BootDisk {
        device: "/dev/sda".into(),
        data: true,
    };
    let sha = "ab".repeat(32);
    let env = fleet::script_env(&b, false, Some(&sha));
    assert_eq!(
        env,
        format!("BOOT_DISK='/dev/sda' BOOT_DATA=1 KEEP_DATA=0 IMAGE_SHA256='{sha}'")
    );
    let quoted = BootDisk {
        device: "/dev/disk/by-id/it's".into(),
        data: false,
    };
    let env = fleet::script_env(&quoted, true, None);
    assert_eq!(
        env,
        "BOOT_DISK='/dev/disk/by-id/it'\\''s' BOOT_DATA=0 KEEP_DATA=1 IMAGE_SHA256=''"
    );
}

#[test]
fn the_provisioning_script_requires_a_boot_disk_and_verifies_the_image() {
    let script = std::fs::read_to_string(
        super::build::iso_dir()
            .unwrap()
            .join("image")
            .join("provision-rescue.sh"),
    )
    .unwrap();
    assert!(
        !script.contains("BOOT_DISK:-/dev/sda"),
        "no default boot disk"
    );
    assert!(
        script.contains("${BOOT_DISK:?"),
        "refuses without BOOT_DISK"
    );
    assert!(script.contains("sha256sum -c"), "checks IMAGE_SHA256");
    assert!(
        script.contains("sgdisk -e"),
        "the backup GPT moves to the disk's end"
    );
    assert!(
        script.contains("azlin-data0"),
        "the boot disk's data partition"
    );
}

// ---- TLS of a provisioned node --------------------------------------------------------------------

#[test]
fn a_provisioned_node_serves_s3_over_tls_on_443_and_plain_http_only_when_asked() {
    let (ports, tls) = fleet::provisioned_tls(false);
    assert_eq!((ports.s3, ports.cluster, ports.admin), (443, 7000, 9100));
    assert!(tls.enabled);
    assert_eq!(tls.plain_port, None);
    let (ports, tls) = fleet::provisioned_tls(true);
    assert_eq!(ports.s3, 443);
    assert_eq!(tls.plain_port, Some(9000));
    assert!(
        !tls.plain_after_cert,
        "the fallback ends with the first certificate"
    );
}

#[test]
fn provisioning_without_a_certificate_needs_the_plain_http_fallback() {
    assert_eq!(fleet::tls_preflight(true, false), Ok(None));
    let refused = fleet::tls_preflight(false, false).unwrap_err();
    assert!(refused.contains("azctl cert issue") && refused.contains("--plain-http"));
    let warned = fleet::tls_preflight(false, true).unwrap().unwrap();
    assert!(warned.contains("plain HTTP"), "{warned}");
}

#[test]
fn health_is_probed_at_the_nodes_ip_before_dns_names_it() {
    let (tls_on, plain) = (
        fleet::provisioned_tls(false).1,
        fleet::provisioned_tls(true).1,
    );
    let url = "https://n2345003.s3-trial.azlin.io";
    let (probe, pin) = fleet::health_probe(url, "203.0.113.12", &tls_on, true);
    assert_eq!(probe, "https://n2345003.s3-trial.azlin.io/health");
    let (host, addr) = pin.unwrap();
    assert_eq!(host, "n2345003.s3-trial.azlin.io");
    assert_eq!(addr.to_string(), "203.0.113.12:443");
    // no certificate yet: the plain port on the IP
    let (probe, pin) = fleet::health_probe(url, "203.0.113.12", &plain, false);
    assert_eq!(probe, "http://203.0.113.12:9000/health");
    assert!(pin.is_none());
    // a node without TLS (a local stack): its URL as it is
    let (probe, pin) =
        fleet::health_probe("http://127.0.0.1:9001", "127.0.0.1", &Tls::default(), false);
    assert_eq!(probe, "http://127.0.0.1:9001/health");
    assert!(pin.is_none());
}

// ---- releases and images --------------------------------------------------------------------------

fn sums() -> Vec<SumEntry> {
    [
        ("azinit-x86_64", "11"),
        ("cloud-x86.bzImage", "22"),
        ("cloud-x86.img.zst", "33"),
        ("cloud-x86.iso", "44"),
        ("qemu-arm64.Image", "55"),
        ("sx65.bzImage", "66"),
        ("sx65.img.zst", "77"),
        ("data-blank.img.zst", "88"),
    ]
    .iter()
    .map(|(f, h)| SumEntry {
        sha256: h.to_string(),
        file: f.to_string(),
    })
    .collect()
}

#[test]
fn a_release_has_a_row_per_kernel_and_per_disk_image_named_as_node_provision_looks_it_up() {
    let base = "https://b1.s3-trial.azlin.io/azlin-releases/v1";
    let rows = release::release_rows(&sums(), base);
    let find = |t: &str| rows.iter().find(|r| r.0 == t).cloned();
    assert_eq!(
        find("sx65"),
        Some(("sx65".into(), format!("{base}/sx65.bzImage"), "66".into()))
    );
    assert_eq!(
        find("sx65.img"),
        Some((
            "sx65.img".into(),
            format!("{base}/sx65.img.zst"),
            "77".into()
        ))
    );
    assert_eq!(find("cloud-x86.img").map(|r| r.2), Some("33".into()));
    assert_eq!(find("qemu-arm64").map(|r| r.2), Some("55".into()));
    assert_eq!(
        rows.len(),
        5,
        "no rows for the binary, the ISO or the blank data disk: {rows:?}"
    );
    // the row `node provision` asks for (`<target>.img`, fleet::image_url_for)
    assert!(rows.iter().any(|r| r.0 == format!("{}.img", "sx65")));
}

#[test]
fn the_rows_point_where_the_bytes_went() {
    let block = "https://b1.s3-trial.azlin.io";
    let r2 = "https://acct.r2.cloudflarestorage.com";
    assert_eq!(
        release::publish_base("v1", Some((block, true)), Some((r2, true))),
        Some(format!("{block}/azlin-releases/v1"))
    );
    assert_eq!(
        release::publish_base("v1", Some((block, false)), Some((r2, true))),
        Some(format!("{r2}/azlin-releases/v1")),
        "the first server: no block serves yet, R2 has it"
    );
    assert_eq!(
        release::publish_base("v1", None, Some((r2, true))),
        Some(format!("{r2}/azlin-releases/v1"))
    );
    assert_eq!(
        release::publish_base("v1", Some((block, false)), None),
        None
    );
    assert_eq!(release::publish_base("v1", None, None), None);
}

#[test]
fn an_image_on_r2_is_presigned_one_on_a_block_is_fetched_as_it_is() {
    let blocks = vec!["https://b1.s3-trial.azlin.io".to_string()];
    let r2 = Some("https://acct.r2.cloudflarestorage.com");
    let on_block = "https://b1.s3-trial.azlin.io/azlin-releases/v1/sx65.img.zst";
    assert_eq!(
        fleet::image_source(on_block, &blocks, r2),
        ImageSource::Block
    );
    let on_r2 = "https://acct.r2.cloudflarestorage.com/azlin-releases/v1/sx65.img.zst";
    assert_eq!(fleet::image_source(on_r2, &blocks, r2), ImageSource::R2);
    let github = "https://github.com/fschutt/azul-apps/releases/download/v1/sx65.img.zst";
    assert_eq!(fleet::image_source(github, &blocks, r2), ImageSource::Other);
    assert_eq!(
        fleet::image_source(on_r2, &blocks, None),
        ImageSource::Other
    );
}

// ---- the Cloudflare load balancer ---------------------------------------------------------------

fn node(id: i64, block_id: i64, ipv4: Option<&str>) -> azlin_proto::control::Node {
    azlin_proto::control::Node {
        id,
        block_id,
        slot: id as u32,
        name: format!("n{id}"),
        sign_pubkey: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: format!("https://n{id}.s3-trial.azlin.io"),
        desired_release: None,
        created_at: 0,
        ipv4: ipv4.map(String::from),
        ipv6: None,
        site: None,
        target: None,
        datacenter: None,
    }
}

#[test]
fn the_monitor_checks_health_over_https_and_validates_the_certificate() {
    let m = providers::monitor_body();
    assert_eq!(m["type"], "https");
    assert_eq!(m["path"], "/health");
    assert_eq!(m["expected_codes"], "200");
    assert_eq!(m["allow_insecure"], false);
    assert_eq!(
        m["description"], "azlin /health",
        "lb sync finds it again by this"
    );
}

#[test]
fn every_origin_sends_its_blocks_name_so_the_health_check_has_sni() {
    let block = azlin_proto::control::Block {
        id: 1,
        name: "b1".into(),
        endpoint: "https://b1.s3-trial.azlin.io".into(),
        box_pubkey: String::new(),
        k: 1,
        m: 0,
        created_at: 0,
        backend: "local".into(),
    };
    let nodes = vec![node(1, 1, Some("203.0.113.10")), node(2, 1, None)];
    let origins = providers::pool_origins(&block, &nodes, "s3-trial.azlin.io");
    assert_eq!(origins.len(), 1, "a node without an IPv4 is no origin");
    assert_eq!(origins[0]["name"], "n1");
    assert_eq!(origins[0]["address"], "203.0.113.10");
    assert_eq!(origins[0]["enabled"], true);
    assert_eq!(
        origins[0]["header"]["Host"],
        serde_json::json!(["b1.s3-trial.azlin.io"])
    );
}

// ---- node Turso tokens -----------------------------------------------------------------------------

#[test]
fn a_node_token_comes_from_turso_or_the_local_seed_and_is_never_empty() {
    use fleet::TokenSource;
    assert_eq!(
        fleet::node_token_source(true, true),
        Ok(TokenSource::Platform)
    );
    assert_eq!(
        fleet::node_token_source(true, false),
        Ok(TokenSource::Platform)
    );
    assert_eq!(
        fleet::node_token_source(false, true),
        Ok(TokenSource::LocalSeed)
    );
    let err = fleet::node_token_source(false, false).unwrap_err();
    assert!(err.contains("token-server.turso_api_token"), "{err}");
}

#[test]
fn the_turso_platform_needs_its_token_its_org_and_its_database() {
    let some = |s: &str| Some(s.to_string());
    let p = secrets::turso_platform_from(some("t"), some("azlin"), some("azlin-trial")).unwrap();
    assert_eq!((p.api_token.as_str(), p.org.as_str()), ("t", "azlin"));
    assert_eq!(p.database, "azlin-trial");
    assert_eq!(p.base, None);
    assert!(secrets::turso_platform_from(some("t"), None, some("azlin-trial")).is_none());
    assert!(secrets::turso_platform_from(some(""), some("azlin"), some("db")).is_none());
}

#[test]
fn the_token_worker_gets_what_it_mints_node_tokens_with() {
    let vars: Vec<&str> = secrets::TOKEN_SERVER_SECRETS
        .iter()
        .map(|(_, v)| *v)
        .collect();
    for v in [
        "TOKEN_MASTER",
        "CONTROL_TOKEN",
        "CONTROL_URL",
        "ISSUER_KEYS",
    ] {
        assert!(vars.contains(&v), "{v} as before: {vars:?}");
    }
    for v in ["TURSO_API_TOKEN", "TURSO_ORG", "TURSO_DATABASE"] {
        assert!(vars.contains(&v), "{v}: {vars:?}");
    }
    let keys: Vec<&str> = secrets::TOKEN_SERVER_SECRETS
        .iter()
        .map(|(k, _)| *k)
        .collect();
    assert!(keys.contains(&"turso_api_token"));
    // cash by post (CONTRACT cash v1): the codes' key and the postal address
    for (k, v) in [("cash_key", "CASH_KEY"), ("cash_mail_to", "CASH_MAIL_TO")] {
        assert!(keys.contains(&k) && vars.contains(&v), "{k} -> {v}");
    }
}

#[test]
fn the_token_worker_gets_the_payment_providers_secrets_kept_apart_from_its_vars() {
    // test keys in trial, live keys in live: each environment's own file
    for (key, var) in [
        ("provider_stripe_secret_key", "PROVIDER_STRIPE_SECRET_KEY"),
        (
            "provider_stripe_webhook_secret",
            "PROVIDER_STRIPE_WEBHOOK_SECRET",
        ),
        (
            "provider_gocardless_secret_key",
            "PROVIDER_GOCARDLESS_SECRET_KEY",
        ),
        (
            "provider_gocardless_webhook_secret",
            "PROVIDER_GOCARDLESS_WEBHOOK_SECRET",
        ),
    ] {
        assert!(
            secrets::TOKEN_SERVER_SECRETS.contains(&(key, var)),
            "{key} -> {var}"
        );
        let template = secrets::TEMPLATES
            .iter()
            .find(|(_, f, _)| *f == "token-server.yaml")
            .map(|(_, _, t)| *t)
            .unwrap_or_default();
        assert!(
            template.contains(&format!("{key}:")),
            "token-server.yaml names {key}"
        );
    }
    // which providers and the publishable key are not secret: the Worker's vars
    let toml = include_str!("../../../../azworker/token/wrangler.toml");
    for var in [
        "PROVIDERS",
        "PAY_BASE_URL",
        "PROVIDER_STRIPE_PUBLIC",
        "PROVIDER_STRIPE_FIELDS_PAGE",
    ] {
        assert!(toml.contains(&format!("{var} = ")), "{var} in [vars]");
    }
}

#[test]
fn a_postal_address_in_the_secrets_repo_reads_as_json() {
    let yaml =
        "cash_mail_to: '{\"name\": \"Op\", \"lines\": [\"Box 1\", \"12345 Town\"]}'   # cash\n";
    let v = secrets::yaml_get(yaml, "cash_mail_to").expect("set");
    let c = azlin_token::cash::CashConfig::from_parts(Some("k".into()), Some(&v));
    let c = c.expect("an address").expect("cash on");
    assert_eq!(c.mail_to.name, "Op");
    assert_eq!(c.mail_to.lines, ["Box 1", "12345 Town"]);
}

#[test]
fn a_local_jwt_seed_counts_only_for_a_local_sqld() {
    assert!(fleet::local_sqld(Some("libsql://127.0.0.1:8080?tls=0")));
    assert!(fleet::local_sqld(Some("http://localhost:8080")));
    assert!(
        fleet::local_sqld(Some("libsql://10.0.2.2:8080?tls=0")),
        "the VMs' host"
    );
    assert!(!fleet::local_sqld(Some(
        "libsql://azlin-trial-azlin.aws-eu-west-1.turso.io"
    )));
    assert!(!fleet::local_sqld(Some(
        "https://azlin-trial-azlin.turso.io"
    )));
    assert!(!fleet::local_sqld(None));
}

// ---- the node's network ------------------------------------------------------------------------------

#[test]
fn the_gateway_is_robots_for_the_main_ip_not_a_guess() {
    let doc = serde_json::json!({"ip": {"ip": "123.123.123.123", "gateway": "123.123.123.97",
        "mask": 27, "broadcast": "123.123.123.127", "server_number": 321}});
    assert_eq!(
        fleet::gateway_from(&doc, "123.123.123.123"),
        "123.123.123.97"
    );
    let mask_only = serde_json::json!({"ip": {"mask": 27}});
    assert_eq!(
        fleet::gateway_from(&mask_only, "123.123.123.123"),
        "123.123.123.97"
    );
    let mask_29 = serde_json::json!({"ip": {"mask": 29}});
    assert_eq!(fleet::gateway_from(&mask_29, "10.0.0.13"), "10.0.0.9");
    assert_eq!(
        fleet::gateway_from(&serde_json::Value::Null, "123.123.123.123"),
        "123.123.123.65",
        "no answer: the /26 guess as before"
    );
}

#[test]
fn a_robot_node_gets_a_static_32_and_a_cloud_node_dhcp() {
    let n = fleet::node_net(&robot(), "203.0.113.12", Some("2001:db8::2"), "203.0.113.1");
    assert!(!n.dhcp);
    assert_eq!(n.addr, vec!["203.0.113.12/32", "2001:db8::2/64"]);
    assert_eq!(n.gateway4.as_deref(), Some("203.0.113.1"));
    assert_eq!(n.gateway6.as_deref(), Some("fe80::1"));
    let c = fleet::node_net(&cloud(), "203.0.113.50", None, "ignored");
    assert!(c.dhcp && c.addr.is_empty() && c.gateway4.is_none());
}
