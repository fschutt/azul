//! RF29 steps 1 and 3: the table of overrides is complete from both sides (every `[dev]` field and
//! every `cfg(feature = "dev")` site is accounted), and `active` reads a node's shape.

use std::collections::BTreeSet;

use crate::node_toml::{Dev, NodeToml};
use crate::pins::gate::{Allow, Gate, Needle, Root};
use crate::shape::{active, toml_path_is_probed, Dim, Override, Probe, Source, OVERRIDES};
use crate::units::{ByteSize, Secs};

const SEED: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn node(extra: &str) -> NodeToml {
    NodeToml::parse(&format!(
        "node_id = 1\nseed = \"{SEED}\"\ncontrol_token = \"t\"\n{extra}"
    ))
    .unwrap()
}

/// A node.toml as a production node has it: TLS on the S3 port and nothing of the dev stack.
fn production() -> NodeToml {
    node("[tls]\nenabled = true\n")
}

fn shape_of(n: &NodeToml, args: &[&str], env: &[(&str, &str)]) -> Vec<&'static str> {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let lookup = move |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    active(&Probe {
        node: n,
        args: &args,
        env: &lookup,
    })
    .into_iter()
    .map(|o| o.id)
    .collect()
}

#[test]
fn the_table_has_unique_ids_and_a_reason_for_every_row() {
    let mut ids = BTreeSet::new();
    for o in OVERRIDES {
        assert!(ids.insert(o.id), "{}: twice", o.id);
        assert!(
            o.id.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{}: ids are kebab-case",
            o.id
        );
        assert!(!o.production.is_empty() && !o.why.is_empty(), "{}", o.id);
    }
    // every dimension is used: a row's dimension is not a formality
    for d in [
        Dim::Timing,
        Dim::Transport,
        Dim::Security,
        Dim::Clock,
        Dim::Storage,
        Dim::Topology,
    ] {
        assert!(OVERRIDES.iter().any(|o| o.dim == d), "{d:?}");
    }
}

/// RF29 `every_dev_field_is_registered`: `Dev` serialises to its fields; the literal below has
/// every one (a new field does not compile until it is listed here), and the rows that name a
/// `[dev]` key are exactly those fields.
#[test]
fn every_dev_field_is_registered() {
    let dev = Dev {
        release_override: Some("x".into()),
        clock_offset_secs: 1,
        poll_interval_secs: Some(Secs::new(1)),
        cache_max_age_secs: Some(Secs::new(1)),
        repair_rate_bytes: Some(ByteSize::new(1)),
        delete_flag_secs: Some(Secs::new(1)),
        delete_purge_secs: Some(Secs::new(1)),
        release_pubkeys: vec!["k".into()],
        upgrade_poll_secs: Some(Secs::new(1)),
        drain_secs: Some(Secs::new(1)),
        generation_overlap_secs: Some(Secs::new(1)),
        dns_min_ttl_secs: Some(Secs::new(1)),
        virtual_disks: true,
        admin_token_lifetime_secs: Some(Secs::new(1)),
        read_slots: Some(1),
        start_step_budget_secs: Some(Secs::new(1)),
        start_delay_secs: Some(Secs::new(1)),
    };
    let wire = serde_json::to_value(&dev).unwrap();
    let fields: BTreeSet<String> = wire.as_object().unwrap().keys().cloned().collect();
    let rows: BTreeSet<String> = OVERRIDES
        .iter()
        .filter_map(|o| match o.source {
            Source::Dev(k) => Some(k.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(fields.len(), 17, "{fields:?}");
    assert_eq!(rows, fields, "[dev] fields and OVERRIDES' Dev rows differ");
    // each field set to a sentinel reads as active, and the default Dev reads as none
    let mut n = production();
    n.dev = dev.clone();
    let reported = shape_of(&n, &[], &[]);
    for o in OVERRIDES {
        if let Source::Dev(key) = o.source {
            assert!(
                reported.contains(&o.id),
                "[dev] {key} is set but not reported"
            );
        }
    }
    assert_eq!(reported.len(), fields.len(), "{reported:?}");
    assert!(shape_of(&production(), &[], &[]).is_empty());
}

/// Every key outside `[dev]` that a row names is one `active` can read, and each is reported when
/// it is set; a flag and a variable likewise. Production's shape is empty.
#[test]
fn an_override_is_active_when_it_is_set_and_not_before() {
    for o in OVERRIDES {
        if let Source::Toml(path) = o.source {
            assert!(toml_path_is_probed(path), "{}: {path} is not probed", o.id);
        }
    }
    assert_eq!(shape_of(&production(), &[], &[]), Vec::<&str>::new());
    let cases: [(&str, &str); 7] = [
        ("ntp-off", "ntp = [\"off\"]\n[tls]\nenabled = true\n"),
        ("bind", "bind = \"127.0.0.1\"\n[tls]\nenabled = true\n"),
        (
            "data-dirs",
            "data_dirs = [\"/tmp/d1\"]\n[tls]\nenabled = true\n",
        ),
        ("iroh-port-0", "[iroh]\nport = 0\n[tls]\nenabled = true\n"),
        (
            "iroh-lookup-none",
            "[iroh]\naddress_lookup = \"none\"\n[tls]\nenabled = true\n",
        ),
        (
            "firewall-off",
            "[firewall]\nenabled = false\n[tls]\nenabled = true\n",
        ),
        ("tls-off", "[tls]\nenabled = false\n"),
    ];
    for (id, toml) in cases {
        assert_eq!(shape_of(&node(toml), &[], &[]), vec![id], "{id}");
    }
    assert_eq!(
        shape_of(&production(), &["--fast-raft"], &[]),
        vec!["arg-fast-raft"]
    );
    assert_eq!(
        shape_of(
            &production(),
            &["--max-volume-bytes", "4096"],
            &[("AZLIN_DISK_TOTAL", "1"), ("AZLIN_RELEASE_OVERRIDE", "9.9")]
        ),
        vec![
            "arg-max-volume-bytes",
            "env-release-override",
            "env-disk-total"
        ],
        "in the table's order"
    );
    // the stack's own rows are not a node's to report
    for o in OVERRIDES
        .iter()
        .filter(|o| matches!(o.source, Source::Stack(_)))
    {
        assert!(!shape_of(&production(), &[], &[]).contains(&o.id));
    }
}

fn dev_sites() -> Vec<Needle> {
    vec![Needle::text(
        r#"feature = "dev""#,
        &[r#"if cfg!(feature = "dev") { 1 } else { 2 }"#],
        &[r#"if cfg!(feature = "dist") { 1 } else { 2 }"#],
    )]
}

/// RF29 `every_cfg_dev_site_is_accounted`: where the node and azctl choose by the `dev` feature.
/// Each site is a place where a test build differs from the shipped one; the counts only go down,
/// and a new site is a decision (a row in [`OVERRIDES`] if it changes the shape, an allowance
/// here with its reason if it does not). The `#[cfg(test)]` items are not code the gate reads.
#[test]
fn every_cfg_dev_site_is_accounted() {
    const ROOTS: [Root; 2] = [
        Root {
            dir: "iso/crates/azinit/src",
            min_files: 100,
        },
        Root {
            dir: "iso/crates/azctl/src",
            min_files: 120,
        },
    ];
    const NEEDLE: &str = r#"feature = "dev""#;
    let allows = [
        Allow::exactly("iso/crates/azinit/src/s3d/mod.rs", NEEDLE, 2, "BUILD, the dev release behaviour hook"),
        Allow::exactly("iso/crates/azinit/src/s3d/meta/db.rs", NEEDLE, 1, "all_chunks, the simulation's read of every live chunk"),
        Allow::exactly("iso/crates/azctl/src/ctx.rs", NEEDLE, 1, "a helper only a dev build calls (dead_code allowance)"),
        Allow::exactly("iso/crates/azctl/src/lib.rs", NEEDLE, 4, "the node role: a dev build runs any node, what ships the local cluster's only; the build's name; the cluster's servers bind the loopback alone"),
        Allow::exactly("iso/crates/azctl/src/ctl/command_spec.rs", NEEDLE, 1, "the row of `test sim`: AzCtl for a customer has no simulation in it"),
        Allow::exactly("iso/crates/azctl/src/ctl/dev.rs", NEEDLE, 1, "the shipped cluster trusts no key"),
        Allow::exactly("iso/crates/azctl/src/ctl/devsim.rs", NEEDLE, 1, "servers in VMs need a dev build's image (`vms_ok`)"),
        Allow::exactly("iso/crates/azctl/src/ctl/mod.rs", NEEDLE, 2, "the Sim subcommand and its arm"),
        Allow::exactly("iso/crates/azctl/src/ctl/approvers.rs", NEEDLE, 3, "a release build lists no stand-in for a phone, and signs a list with the release key"),
        Allow::exactly("iso/crates/azctl/src/ctl/release.rs", NEEDLE, 1, "a release build neither trusts nor makes the dev release keys"),
        Allow::exactly("iso/crates/azctl/src/ctl/relkey.rs", NEEDLE, 3, "the dev key and the run key are made and sign only in a dev build"),
        Allow::exactly("iso/crates/azctl/src/ctl/setup.rs", NEEDLE, 1, "the setup page says whether this is a dev build"),
        Allow::exactly("iso/crates/azctl/src/ctl/testing/mod.rs", NEEDLE, 2, "the simulation harness modules"),
    ];
    Gate {
        name: "every_cfg_dev_site_is_accounted",
        roots: &ROOTS,
        needles: dev_sites(),
        allows: &allows,
    }
    .run();
}

#[test]
fn a_row_names_where_it_is_set() {
    let rows: &[Override] = OVERRIDES;
    assert!(rows.len() >= 28);
    assert_eq!(
        rows.iter()
            .filter(|o| matches!(o.source, Source::Stack(_)))
            .count(),
        2,
        "the Intervals table and the control-plane engine"
    );
}
