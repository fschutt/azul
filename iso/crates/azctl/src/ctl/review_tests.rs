//! iso/docs/REVIEW-AZCTL-2026-10.md: one test (or a few) per finding, named after what azctl does
//! right. No Turso, no network: the pure parts of each fix.

use serde_json::json;

use super::out;

// ---- H2 / C1 / H1: a run that stops halfway says what it did ------------------------------------------

#[test]
fn a_run_that_stops_before_changing_anything_answers_with_the_bare_error() {
    let p = out::Progress::new();
    let e = p.fail(out::err(out::UNREACHABLE, "turso did not answer"));
    assert!(e.downcast_ref::<out::HalfDone>().is_none());
    let body = serde_json::to_value(out::error_body(&e)).unwrap();
    assert!(
        body["error"].get("completed").is_none(),
        "no completed list: {body}"
    );
    assert!(
        body["error"].get("next").is_none(),
        "no next command: {body}"
    );
}

#[test]
fn a_run_that_stops_halfway_lists_what_it_did_and_how_to_finish_and_keeps_the_kind_of_its_cause() {
    let mut p = out::Progress::new();
    p.did("created the cloud server n5 (billed by the hour)");
    p.did("registered node n5 in block b1 slot 2");
    p.next("azctl node provision n5 --block b1 --slot 2 --yes");
    let e = p.fail(out::err(
        out::UNREACHABLE,
        "the rescue system did not answer",
    ));
    assert_eq!(
        out::kind_of(&e),
        out::UNREACHABLE,
        "the cause decides the kind"
    );
    let body = serde_json::to_value(out::error_body(&e)).unwrap();
    assert_eq!(
        body["error"]["completed"],
        json!([
            "created the cloud server n5 (billed by the hour)",
            "registered node n5 in block b1 slot 2"
        ])
    );
    assert_eq!(
        body["error"]["next"],
        "azctl node provision n5 --block b1 --slot 2 --yes"
    );
    let msg = body["error"]["message"].as_str().unwrap();
    assert!(msg.contains("stopped halfway"), "{msg}");
    assert!(
        msg.contains("registered node n5 in block b1 slot 2"),
        "{msg}"
    );
    assert!(msg.contains("the rescue system did not answer"), "{msg}");
    assert!(
        msg.contains("azctl node provision n5 --block b1 --slot 2 --yes"),
        "{msg}"
    );
}

#[test]
fn checking_a_result_wraps_only_its_error() {
    let mut p = out::Progress::new();
    p.did("ordered server 1 of 3 (transaction B20261010-1)");
    let ok: anyhow::Result<u32> = p.check(Ok(7));
    assert_eq!(ok.unwrap(), 7);
    let failed: anyhow::Result<u32> = p.check(Err(anyhow::anyhow!("POST timed out")));
    let e = failed.unwrap_err();
    let half = e
        .downcast_ref::<out::HalfDone>()
        .expect("the progress rides along");
    assert_eq!(
        half.completed,
        vec!["ordered server 1 of 3 (transaction B20261010-1)"]
    );
    assert_eq!(p.completed().len(), 1);
}

// ---- C1: node replace plans first and removes the old node only when the new one can come -------------

fn node(
    id: i64,
    block_id: i64,
    slot: u32,
    name: &str,
) -> super::signed::Signed<azlin_proto::control::Node> {
    super::signed::Signed::for_test(azlin_proto::control::Node {
        id,
        block_id,
        slot,
        name: name.into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: format!("10.0.0.{id}:7000"),
        public_url: format!("https://{name}.s3.example"),
        desired_release: None,
        created_at: 1_759_000_000,
        ipv4: Some(format!("203.0.113.{id}")),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
}

#[test]
fn the_slot_of_the_node_being_replaced_counts_as_free() {
    use super::fleet::slot_holder;
    let nodes = vec![
        node(3, 1, 2, "n3"),
        node(4, 1, 0, "n4"),
        node(9, 2, 2, "n9"),
    ];
    assert_eq!(slot_holder(&nodes, 1, 2, Some("n3")), None);
    assert_eq!(slot_holder(&nodes, 1, 2, None), Some("n3".to_string()));
    assert_eq!(
        slot_holder(&nodes, 1, 0, Some("n3")),
        Some("n4".to_string()),
        "another node's slot stays taken"
    );
    assert_eq!(slot_holder(&nodes, 1, 1, None), None, "an empty slot");
}

#[test]
fn a_replace_plan_is_its_own_document_and_removes_the_old_node_before_the_new_one_registers() {
    let mut prov = out::Action::destructive(
        "node provision",
        true,
        "Provision server #2345 at dc1 as n3r into block b1 slot 2 (wipes its disks)",
        super::target::Targets::one(super::target::Target::new(
            super::target::TargetKind::Server,
            "server #2345 at dc1",
        )),
    );
    prov.steps
        .push("register node n3r in block b1 slot 2 (seed, node.toml, ...)".into());
    prov.warnings.push("the image is not checked".into());
    let new = super::fleet::Server::dedicated("dc1", "2345");
    let a = super::fleet::replace_plan(prov, "n3", "b1", 2, &new, true);
    assert_eq!(a.action, "node replace");
    assert!(a.dry_run, "still a plan");
    assert!(a.is_destructive());
    assert!(
        a.summary.contains("n3") && a.summary.contains("2345"),
        "{}",
        a.summary
    );
    assert!(
        a.steps[0].contains("remove n3") && a.steps[0].contains("one transaction"),
        "{:?}",
        a.steps
    );
    assert!(
        a.steps[1].contains("new box key for block b1"),
        "M11: the block is rekeyed before the newcomer: {:?}",
        a.steps
    );
    assert!(a.steps[2].contains("register node n3r"), "{:?}", a.steps);
    assert!(
        a.steps.last().unwrap().contains("cancel"),
        "--cancel-old is the last step: {:?}",
        a.steps
    );
    assert_eq!(a.warnings, vec!["the image is not checked".to_string()]);
}

#[test]
fn a_provision_plan_lists_what_would_make_the_run_refuse() {
    use super::fleet::refusals;
    let mut refusing = out::Action::new("node provision", true, "...");
    refusing.details = json!({"refuses": ["no published cloud-x86.img: `azctl release publish <tag>`, or --image-url"]});
    assert_eq!(
        refusals(&refusing),
        vec![
            "no published cloud-x86.img: `azctl release publish <tag>`, or --image-url".to_string()
        ]
    );
    let mut fine = out::Action::new("node provision", true, "...");
    fine.details = json!({"refuses": []});
    assert!(refusals(&fine).is_empty());
    let old_plan = out::Action::new("node provision", true, "...");
    assert!(refusals(&old_plan).is_empty(), "no list: nothing refuses");
}

#[test]
fn the_old_node_leaves_in_one_transaction_its_key_rows_first() {
    let stmts = super::fleet::remove_node_stmts(7);
    assert_eq!(stmts.len(), 3);
    assert!(stmts[0]
        .sql
        .starts_with("delete from block_keys where node_id = ?"));
    assert!(stmts[1].sql.starts_with("delete from nodes where id = ?"));
    assert!(
        stmts[2]
            .sql
            .starts_with("delete from node_tokens where node_id = ?"),
        "M10: no renewal is left for it"
    );
}

#[test]
fn a_replace_that_stops_after_the_removal_is_finished_by_the_provision_it_was_running() {
    let boot = super::fleet::BootDisk {
        device: "/dev/sda".into(),
        data: false,
        meta: None,
    };
    assert_eq!(
        super::fleet::finish_replace_command(
            "dc1",
            "2345",
            "b1",
            2,
            "n3r",
            &boot,
            &["/dev/sdb".into(), "/dev/sdc".into()],
            true,
            false
        ),
        "azctl node provision 2345 --provider dc1 --block b1 --slot 2 --name n3r --boot-disk /dev/sda --data-disk /dev/sdb --data-disk /dev/sdc --no-boot-disk-data --plain-http --yes"
    );
    // the metadata SSD `node replace --meta-disk` named goes into the finishing provision
    let with_ssd = super::fleet::BootDisk {
        meta: Some("/dev/nvme1n1".into()),
        ..boot
    };
    assert_eq!(
        super::fleet::finish_replace_command(
            "dc1",
            "2345",
            "b1",
            2,
            "n3r",
            &with_ssd,
            &["/dev/sdb".into()],
            false,
            false
        ),
        "azctl node provision 2345 --provider dc1 --block b1 --slot 2 --name n3r --boot-disk /dev/sda --data-disk /dev/sdb --no-boot-disk-data --meta-disk /dev/nvme1n1 --yes"
    );
    // onto the old node's own server: its disks carry the old node's labels, and the finishing
    // run is no longer shown that server as the node's (the old rows are gone), so it is told
    let own = super::fleet::finish_replace_command(
        "dc1",
        "2345",
        "b1",
        2,
        "n3r",
        &with_ssd,
        &["/dev/sdb".into()],
        false,
        true,
    );
    assert!(own.ends_with(" --wipe-labelled --yes"), "{own}");
}

/// REVIEW28 C2-4 step C: `--wipe-labelled` is a flag of the three commands that format a server's
/// disks, and `node move` refuses it together with `--keep-data` at parse time (the one keeps the
/// disks that carry a node's labels, the other formats them).
#[test]
fn c2_4_c_wipe_labelled_is_a_flag_of_provision_move_and_replace_and_not_with_keep_data() {
    use clap::Parser;
    let parses = |args: &[&str]| {
        let mut all = vec!["azctl", "node"];
        all.extend_from_slice(args);
        super::Cli::try_parse_from(all)
    };
    assert!(parses(&[
        "provision",
        "2345",
        "--block",
        "b1",
        "--slot",
        "2",
        "--wipe-labelled"
    ])
    .is_ok());
    assert!(parses(&["move", "n3", "2345", "--wipe-labelled"]).is_ok());
    assert!(parses(&["replace", "n3", "2345", "--wipe-labelled"]).is_ok());
    assert!(parses(&["move", "n3", "2345", "--keep-data"]).is_ok());
    let both = parses(&["move", "n3", "2345", "--keep-data", "--wipe-labelled"])
        .expect_err("the two cannot go together");
    assert!(both.to_string().contains("cannot be used with"), "{both}");
}

#[test]
fn a_provision_that_stops_after_the_registration_is_finished_by_a_move_onto_the_same_server() {
    let boot = super::fleet::BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: None,
    };
    assert_eq!(
        super::fleet::finish_provision_command(
            "n5",
            "dc1",
            "2345",
            "203.0.113.5",
            &boot,
            &["/dev/sdb".to_string(), "/dev/sdc".to_string()]
        ),
        "azctl node move n5 2345 --provider dc1 --ip 203.0.113.5 --boot-disk /dev/sda --data-disk /dev/sdb --data-disk /dev/sdc --yes"
    );
}

// ---- H1: block order keeps every placed order; H3: a done change never answers with an error ---------

#[test]
fn an_order_that_stops_after_some_servers_names_the_order_for_the_rest() {
    assert_eq!(
        super::providers::order_rest_command(
            "dc1",
            "big-12",
            &["dc-a".to_string(), "dc-b".to_string()],
            2,
            true
        ),
        "azctl block order --provider dc1 --type big-12 --count 2 --locations dc-a,dc-b --uplink-10g"
    );
    assert_eq!(
        super::providers::order_rest_command("dc1", "big-12", &[], 1, false),
        "azctl block order --provider dc1 --type big-12 --count 1"
    );
}

#[test]
fn a_failed_order_says_it_may_have_been_placed() {
    let e = super::providers::order_failed(2, 3, anyhow::anyhow!("operation timed out"));
    let msg = format!("{e:#}");
    assert!(msg.contains("order 2 of 3"), "{msg}");
    assert!(msg.contains("may have been placed"), "{msg}");
    assert!(msg.contains("azctl providers status"), "{msg}");
    assert!(msg.contains("operation timed out"), "{msg}");
}

#[test]
fn a_log_row_that_cannot_be_written_after_a_done_change_is_a_warning_naming_the_change() {
    let w = super::control::log_warning("block-order", "http 503: overloaded");
    assert!(w.contains("done"), "{w}");
    assert!(w.contains("block-order"), "{w}");
    assert!(w.contains("http 503: overloaded"), "{w}");
}

// ---- H2: node move plans first and says what it did when it stops -----------------------------------

fn move_opts(dry_run: bool) -> super::sites::MoveOpts {
    super::sites::MoveOpts {
        node: "n3".into(),
        new_server: "2345".into(),
        provider: Some("dc1".into()),
        create: None,
        location: None,
        site: None,
        profile: None,
        ip: None,
        ipv6: None,
        data_disks: vec![],
        boot_disk: Some("/dev/sda".into()),
        no_boot_disk_data: false,
        meta_disk: None,
        keep_data: true,
        wipe_labelled: false,
        ssh_key: None,
        host_key: None,
        cancel_old: true,
        dry_run,
        yes: false,
    }
}

#[test]
fn a_node_move_plan_is_a_document_with_every_step_in_order() {
    let boot = super::fleet::BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: None,
    };
    let a = super::sites::move_plan(
        &move_opts(true),
        &super::fleet::Server::dedicated("dc1", "2345"),
        "b1",
        2,
        "cloud-x86",
        &boot,
        Some("/c/nodes/n3.toml"),
        None,
    );
    assert_eq!(a.action, "node move");
    assert!(a.dry_run && a.is_destructive());
    assert!(!a.costs_money, "a dedicated server is paid already");
    assert!(a.steps[0].starts_with("drain n3"), "{:?}", a.steps);
    let flash = a.steps.iter().position(|s| s.contains("image")).unwrap();
    let row = a
        .steps
        .iter()
        .position(|s| s.starts_with("update") && s.contains("nodes row"))
        .unwrap();
    assert!(
        flash < row,
        "the row changes after the image is written: {:?}",
        a.steps
    );
    assert!(a.steps.last().unwrap().contains("cancel"), "{:?}", a.steps);
    assert!(a.warnings.is_empty(), "{:?}", a.warnings);
    assert_eq!(a.details["keep_data"], true);
    assert_eq!(a.details["node_toml"], "/c/nodes/n3.toml");
}

#[test]
fn a_node_move_plan_without_the_nodes_toml_says_the_run_refuses() {
    let boot = super::fleet::BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: None,
    };
    let a = super::sites::move_plan(
        &move_opts(true),
        &super::fleet::Server::dedicated("dc1", "2345"),
        "b1",
        2,
        "cloud-x86",
        &boot,
        None,
        None,
    );
    assert!(
        a.warnings
            .iter()
            .any(|w| w.contains("node.toml") && w.contains("the run refuses")),
        "{:?}",
        a.warnings
    );
}

#[test]
fn a_cloud_move_costs_money() {
    let boot = super::fleet::BootDisk {
        device: "/dev/sda".into(),
        data: false,
        meta: None,
    };
    let mut o = move_opts(true);
    o.create = Some("small".into());
    let a = super::sites::move_plan(
        &o,
        &super::fleet::Server::vm("vm1", "n3-new"),
        "b1",
        2,
        "cloud-x86",
        &boot,
        Some("/c/nodes/n3.toml"),
        None,
    );
    assert!(a.costs_money);
    assert!(
        a.steps
            .iter()
            .any(|s| s.contains("create the virtual server") && s.contains("vm1")),
        "{:?}",
        a.steps
    );
}

/// Every call of `<ctl>.rollout_log(..)` in `src` whose result is `?`-ed: a change that is done,
/// turned into an error by its log row (H3).
fn log_rows_that_fail_a_done_change(src: &str) -> usize {
    let flat: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut n = 0;
    let mut rest = flat.as_str();
    while let Some(i) = rest.find(".rollout_log(") {
        let after = &rest[i..];
        let end = after.find(';').unwrap_or(after.len());
        if after[..end].trim_end().ends_with(".await?") {
            n += 1;
        }
        rest = &after[1..];
    }
    n
}

/// Every file azctl compiles is read, not a list of 19 that left out netops.rs, golive.rs, setup.rs,
/// servers.rs and audit.rs - and netops.rs held two of the violations (REVIEW28 C2-16). Test items
/// and comments are left out by the lexer; a file it cannot read fails the gate.
#[test]
fn no_command_turns_a_done_change_into_an_error_because_its_log_row_failed() {
    let files = azlin_proto::pins::gate::files(&[azlin_proto::pins::gate::Root {
        dir: "iso/crates/azctl/src",
        min_files: 120,
    }]);
    let failing: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let n = log_rows_that_fail_a_done_change(&f.text);
            (n > 0).then(|| format!("{}: {n}", f.rel))
        })
        .collect();
    assert!(
        failing.is_empty(),
        "use Ctl::log_done after a change: {failing:?}"
    );
    assert_eq!(
        log_rows_that_fail_a_done_change("ctl.rollout_log(\"ctl\", \"x\", None).await?;"),
        1,
        "the probe finds one"
    );
    assert_eq!(
        log_rows_that_fail_a_done_change(
            "if let Some(w) = ctl.log_done(\"ctl\", \"x\", None).await { a.warnings.push(w); }"
        ),
        0,
        "log_done is the way"
    );
}

// ---- H8 / M4: files that hold secrets are private from their first byte and replaced whole ----------

#[cfg(unix)]
#[test]
fn a_secret_file_is_private_from_its_first_byte_and_replaced_whole() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("nodes").join("n5.toml");
    super::config::write_private(&p, b"seed = \"x\"\n").unwrap();
    let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
    super::config::write_private(&p, b"seed = \"y\"\n").unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"seed = \"y\"\n");
    let left = std::fs::read_dir(p.parent().unwrap()).unwrap().count();
    assert_eq!(left, 1, "no temp file stays behind");
}

/// K3 (azctl's own files): the operator's node.toml copies (the node's seed), the secrets store's
/// encrypted files, the map draft, ctl.toml and dev.json were rewritten in place or renamed
/// without a sync: a crash, a power cut or a full disk left a torn file. Each goes through
/// azinit's DurableFile (directly or through config::write_private) now (dev.rs's dev.json and
/// node.toml too: test review 3 found dev.json still raw). The raw writes left are
/// no state: the secrets editor's scratch file (written, then wiped before it is unlinked) and the
/// boot instructions `server provision` leaves for the operator (servers.rs `boot.txt`).
#[test]
fn k3_azctl_state_files_are_replaced_whole() {
    for (name, src, scratch) in [
        ("node_admin.rs", include_str!("node_admin.rs"), 0),
        ("map.rs", include_str!("map.rs"), 0),
        ("config.rs", include_str!("config.rs"), 0),
        ("servers.rs", include_str!("servers.rs"), 1),
        ("secrets.rs", include_str!("secrets.rs"), 2),
        // the copies of a node's node.toml (its seed) that `vswitch set` and `firewall set`
        // rewrite go through netops::copy_key and config::write_private (REVIEW28 C2-17)
        ("netops.rs", include_str!("netops.rs"), 0),
        ("firewall.rs", include_str!("firewall.rs"), 0),
        // staging files of an import that a re-run rewrites (reproduced.json, manifest.sig,
        // approvers.json, a downloaded artifact): no state
        ("image.rs", include_str!("image.rs"), 4),
        // the kernel's `.part` and its signature (renamed over only after the check) and the pin
        // rewrites in the source files of a checkout
        ("inputs.rs", include_str!("inputs.rs"), 4),
        // dev.json, the dev nodes' node.toml (their seeds) and admin.jwt go through
        // write_private; left raw: the port files, the public JWT key, a byte count and
        // relay.toml (no secret, rewritten by the next `dev up`)
        ("dev.rs", include_str!("dev.rs"), 5),
    ] {
        // test items and comments left out by the lexer (the shared source gate's reading)
        let code = azlin_proto::pins::gate::code(src);
        let raw =
            code.matches("std::fs::write(").count() + code.matches("std::fs::rename(").count();
        assert_eq!(
            raw, scratch,
            "{name} writes or renames a file of azctl's state around DurableFile"
        );
    }
}

/// The statements of a node.toml text that reach `fs::write` (the default mode, readable by
/// everyone) instead of `write_private`: one with `.to_toml()` in it, or one of the next four
/// that writes the variable a `let x = ....to_toml()` bound.
fn node_toml_plain_writes(src: &str) -> Vec<String> {
    // the lexer's reading of the file, test items and comments left out wherever they stand: a cut
    // at the first `#[cfg(test)] mod` read lines 1-108 of the 9,634-line mod.rs, whose first test
    // module is a declaration at line 109 (X-DELTA-OPS-CMD-10)
    let code = azlin_proto::pins::gate::code(src);
    let flat: String = code.split_whitespace().collect::<Vec<_>>().join(" ");
    let stmts: Vec<&str> = flat.split(';').collect();
    let mut bound: Vec<(usize, String)> = Vec::new();
    let mut out = Vec::new();
    for (at, s) in stmts.iter().enumerate() {
        let s = s.trim();
        bound.retain(|(from, _)| at - from <= 4);
        if s.contains(".to_toml()") {
            if let Some(rest) = s.rsplit("let ").next().filter(|_| s.contains("let ")) {
                let name: String = rest
                    .trim_start_matches("mut ")
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() && rest.contains(".to_toml()") {
                    bound.push((at, name));
                }
            }
        }
        if !s.contains("fs::write(") {
            continue;
        }
        let names_bound = bound.iter().any(|(_, b)| {
            s.match_indices(b.as_str()).any(|(i, _)| {
                let before = s[..i].chars().next_back();
                let after = s[i + b.len()..].chars().next();
                !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !after.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
            })
        });
        if s.contains(".to_toml()") || names_bound {
            out.push(s.chars().take(160).collect());
        }
    }
    out
}

/// TESTREVIEW27 review_tests.rs:487: every node.toml azctl writes (it holds the seed and the
/// Turso token) goes through `write_private`, in every file under ctl/ - the earlier test
/// grepped three exact strings in three files while dev.rs wrote two node.tomls with
/// `std::fs::write` at the default mode.
#[test]
fn no_node_toml_is_written_without_write_private() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && !p.to_string_lossy().ends_with("_tests.rs")
            {
                out.push(p);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ctl");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        files.len() > 30,
        "{} files under {}",
        files.len(),
        root.display()
    );
    let mut writers = 0;
    let mut bad = Vec::new();
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        writers += src.matches(".to_toml()").count();
        for s in node_toml_plain_writes(&src) {
            bad.push(format!("{}: {s}", f.display()));
        }
    }
    assert!(writers >= 6, "the scan saw {writers} node.toml writers");
    assert!(
        bad.is_empty(),
        "node.toml written with the default mode: {bad:#?}"
    );
    // the scan itself finds both shapes
    assert_eq!(
        node_toml_plain_writes("std::fs::write(&p, toml.to_toml())?;").len(),
        1
    );
    assert_eq!(
        node_toml_plain_writes("let text = toml.to_toml(); std::fs::write(path, &text)?;").len(),
        1
    );
    assert!(node_toml_plain_writes(
        "let text = toml.to_toml(); config::write_private(p, text.as_bytes())?; std::fs::write(q, context)?;"
    )
    .is_empty());
    // X-DELTA-OPS-CMD-10: a test module that comes FIRST hides nothing that follows it (the old cut
    // read nothing of a file that begins with one, and lines 1-108 of mod.rs), and one that comes
    // last or sits in the middle is left out as before
    assert_eq!(
        node_toml_plain_writes(
            "#[cfg(test)]\nmod disklife_tests;\nfn run() { std::fs::write(&p, node_toml.to_toml()).unwrap(); }"
        )
        .len(),
        1,
        "a plain write after a declared test module is found"
    );
    assert_eq!(
        node_toml_plain_writes(
            "#[cfg(test)]\nmod tests {\n    fn t() { std::fs::write(&p, x.to_toml()).unwrap(); }\n}\nfn run() { config::write_private(&p, x.to_toml().as_bytes())?; }"
        )
        .len(),
        0,
        "a plain write inside a test module is no production write"
    );
}

// ---- H7: a secret never goes on a command line on its way into the keychain -------------------------

#[test]
fn the_macos_keychain_is_used_through_the_security_framework_never_through_a_program() {
    // in-process, nothing reaches a command line at all, and nothing depends on the `security`
    // tool being there
    let src: String = include_str!("keychain.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !src.contains("command(\"security\")"),
        "the macOS Keychain through the `security` program"
    );
    assert!(
        src.contains("passwords::get_generic_password("),
        "the Security framework reads it"
    );
    assert!(
        src.contains("passwords::set_generic_password("),
        "the Security framework writes it"
    );
}

#[test]
fn a_keychain_write_on_windows_reads_the_value_from_stdin() {
    let script = super::keychain::windows_add_script("trial/turso-token");
    assert!(script.contains("[Console]::In.ReadLine()"), "{script}");
    assert!(script.contains("'trial/turso-token'"), "{script}");
}

#[test]
fn the_keychain_file_is_replaced_whole_through_the_private_writer() {
    let src: String = include_str!("keychain.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        src.contains("write_private("),
        "the encrypted file holding every secret is written whole (M4)"
    );
    assert!(
        !src.contains("\"-w\", value"),
        "no `security ... -w <secret>` (H7)"
    );
}

// ---- H4: an issued certificate is never lost to a Turso blip ----------------------------------------

#[cfg(unix)]
#[test]
fn a_certificate_turso_did_not_take_is_kept_private_and_named_for_cert_import() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (c, k) =
        super::cert::keep_issued(dir.path(), "s3.example", 1_791_255_600, "CHAIN", "KEY").unwrap();
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "CHAIN");
    assert_eq!(std::fs::read_to_string(&k).unwrap(), "KEY");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&k), 0o600, "the private key");
    assert!(
        c.to_string_lossy().contains("s3.example-2026-10-06"),
        "{}",
        c.display()
    );
    assert_eq!(
        super::cert::import_command(&c, &k),
        format!(
            "azctl cert import --cert {} --key {} --yes",
            c.display(),
            k.display()
        )
    );
}

#[test]
fn every_certificate_row_set_is_written_in_one_transaction() {
    let src: String = include_str!("cert.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !src.contains("execute_many(&stmts)"),
        "independent statements leave some blocks on the old certificate"
    );
}

// ---- H5: issued vouchers are never lost before their one showing ------------------------------------

#[test]
fn vouchers_go_into_turso_together_and_their_pdf_is_made_before_and_written_after() {
    let src: String = include_str!("voucher.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let issue = &src[src.find("pub async fn issue(").unwrap()..];
    assert!(
        !issue.contains("execute_many(&stmts)"),
        "the inserts are one transaction"
    );
    let render = issue.find("render_pdf(").expect("the PDF is rendered");
    let insert = issue.find("transaction(&stmts)").expect("one transaction");
    assert!(
        render < insert,
        "a PDF that cannot be made stops before any voucher exists"
    );
    assert!(
        issue.contains("warnings.push"),
        "a PDF that cannot be written is a warning beside the codes"
    );
}

// ---- D2: one HTTP client builder in azctl ------------------------------------------------------------

#[test]
fn azctl_builds_its_http_clients_in_one_place() {
    let sources = [
        ("lb.rs", include_str!("../lb.rs")),
        ("build.rs", include_str!("build.rs")),
        ("dev.rs", include_str!("dev.rs")),
        ("devenv.rs", include_str!("devenv.rs")),
        ("fleet.rs", include_str!("fleet.rs")),
        ("inputs.rs", include_str!("inputs.rs")),
        ("testing/mod.rs", include_str!("testing/mod.rs")),
        (
            "testing/dev_helpers.rs",
            include_str!("testing/dev_helpers.rs"),
        ),
    ];
    for (name, src) in sources {
        assert!(
            !src.contains("reqwest::Client::builder()") && !src.contains("reqwest::Client::new()"),
            "{name} builds its own client: use ctl::http"
        );
    }
}

/// The clients whose far end is known trust only that far end's CA: the off-site upload goes
/// through the off-site target's pinned client, and the Turso Platform API through the control plane's
/// Amazon roots, never through a client with the whole public set.
#[test]
fn the_offsite_upload_and_the_turso_platform_api_use_pinned_clients() {
    // the export upload lives in offsite.rs (upload_export); mod.rs only calls it
    for (name, src) in [
        ("mod.rs", include_str!("mod.rs")),
        ("offsite.rs", include_str!("offsite.rs")),
    ] {
        assert!(
            !src.contains("DavClient::new(&target, reqwest::Client::new())"),
            "{name}: the off-site upload builds a client with the public roots"
        );
    }
    assert!(include_str!("offsite.rs").contains("azinit::s3d::offsite::http_client(&target, None)"));
    let fleet = include_str!("fleet.rs");
    assert!(
        !fleet.contains("Reqwest::new("),
        "fleet.rs calls the Turso Platform API with the public roots"
    );
    assert!(fleet.contains("Reqwest::turso_platform("));
}

/// N-22: the two commands that make a node.toml for real hardware write its `[offsite]` from the
/// secrets repo (or refuse), and both take `--no-offsite` as the only way to skip it.
#[test]
fn node_provision_and_server_add_write_the_off_site_section() {
    for (name, src) in [
        ("fleet.rs", include_str!("fleet.rs")),
        ("servers.rs", include_str!("servers.rs")),
    ] {
        assert!(
            src.contains("super::offsite::for_new_node("),
            "{name} makes a node.toml without deciding its [offsite]"
        );
        assert!(
            src.contains("toml.offsite = "),
            "{name} never writes [offsite]"
        );
    }
    let main = include_str!("mod.rs");
    assert!(main.contains("no_offsite"), "no --no-offsite flag");
}

#[test]
fn the_shared_client_is_built_once_and_a_timeout_of_its_own_is_honoured() {
    super::http::init().unwrap();
    let a = super::http::shared();
    let b = super::http::shared();
    // clones share one pool; nothing here talks to the network
    drop((a, b));
    assert!(super::http::client(std::time::Duration::from_secs(2)).is_ok());
    assert!(super::http::CONNECT_TIMEOUT <= super::http::DEFAULT_TIMEOUT);
}

// ---- H6 / M1: provider calls retry what is safe to retry and report what they changed ---------------

#[test]
fn only_idempotent_provider_calls_are_retried_and_only_on_a_passing_failure() {
    use super::providers::retryable;
    for m in ["GET", "PUT", "DELETE"] {
        assert!(retryable(m, None), "{m}: a dropped connection");
        assert!(retryable(m, Some(429)), "{m}: rate limited");
        assert!(retryable(m, Some(503)), "{m}: a 5xx");
        assert!(!retryable(m, Some(404)), "{m}: a 4xx is an answer");
        assert!(!retryable(m, Some(401)), "{m}: denied is an answer");
    }
    assert!(
        !retryable("POST", None),
        "a POST (an order, a create) may have been done"
    );
    assert!(!retryable("POST", Some(503)));
}

#[test]
fn a_retry_waits_longer_each_time_and_honours_retry_after_up_to_half_a_minute() {
    use super::providers::retry_wait;
    use std::time::Duration;
    assert_eq!(retry_wait(1, None), Duration::from_secs(1));
    assert_eq!(retry_wait(2, None), Duration::from_secs(2));
    assert_eq!(retry_wait(1, Some("7")), Duration::from_secs(7));
    assert_eq!(retry_wait(1, Some("3600")), Duration::from_secs(30));
    assert_eq!(
        retry_wait(1, Some("Wed, 21 Oct 2015 07:28:00 GMT")),
        Duration::from_secs(1),
        "a date is not read: the schedule's wait"
    );
}

#[test]
fn a_provider_answer_that_is_not_json_is_kept_as_text_never_dropped() {
    use super::providers::body_value;
    assert_eq!(body_value(b""), serde_json::Value::Null);
    assert_eq!(body_value(b"{\"a\":1}"), json!({"a": 1}));
    assert_eq!(body_value(b"<html>oops</html>"), json!("<html>oops</html>"));
}

#[test]
fn the_changes_a_provider_accepted_are_listed_when_a_later_call_fails() {
    use super::providers::{cloudflare, Api, Transport};
    let dir = tempfile::tempdir().unwrap();
    let cf = dir.path().join("cloudflare");
    std::fs::create_dir_all(&cf).unwrap();
    std::fs::write(
        cf.join("POST zones_z_dns_records.json"),
        "{\"result\":{\"id\":\"r1\"}}",
    )
    .unwrap();
    let mut api = Api::new(super::config::CtlConfig::default(), "trial".into(), false);
    api.transport = Transport::Fixtures {
        dir: dir.path().to_path_buf(),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        let body = json!({"type": "A", "name": "n5.s3.example", "content": "203.0.113.5"});
        api.call(&cloudflare(), "POST", "/zones/z/dns_records", Some(body))
            .await
            .unwrap();
        api.call(&cloudflare(), "GET", "/zones/z/dns_records", None)
            .await
            .unwrap_err();
    });
    assert_eq!(
        api.applied(),
        vec!["POST cloudflare /zones/z/dns_records (A n5.s3.example 203.0.113.5)".to_string()],
        "reads are not changes"
    );
    let e = api.halfway(anyhow::anyhow!("PUT failed"), "azctl lb sync --yes");
    let half = e.downcast_ref::<out::HalfDone>().unwrap();
    assert_eq!(half.completed.len(), 1);
    assert_eq!(half.next.as_deref(), Some("azctl lb sync --yes"));
    let none = Api::new(super::config::CtlConfig::default(), "trial".into(), false);
    let bare = none.halfway(anyhow::anyhow!("GET failed"), "azctl lb sync --yes");
    assert!(
        bare.downcast_ref::<out::HalfDone>().is_none(),
        "nothing changed"
    );
}

#[test]
fn under_json_a_provider_sync_runs_only_as_a_plan_or_with_yes() {
    use super::providers::needs_plan_or_yes;
    assert!(needs_plan_or_yes(true, false, false), "it would ask midway");
    assert!(!needs_plan_or_yes(true, true, false), "the plan");
    assert!(!needs_plan_or_yes(true, false, true), "answered");
    assert!(
        !needs_plan_or_yes(false, false, false),
        "a person answers at the terminal"
    );
}

// ---- M2: a secret can come from stdin instead of the command line --------------------------------------

#[test]
fn a_dash_reads_the_secret_from_stdin_and_a_value_on_the_command_line_is_flagged() {
    use super::config::secret_value;
    let mut stdin = std::io::Cursor::new(b"s3cr#et value\n".to_vec());
    assert_eq!(
        secret_value("-", &mut stdin).unwrap(),
        ("s3cr#et value".to_string(), false)
    );
    let mut none = std::io::Cursor::new(Vec::new());
    assert_eq!(
        secret_value("abc", &mut none).unwrap(),
        ("abc".to_string(), true),
        "on the command line: shell history and ps"
    );
    let mut empty = std::io::Cursor::new(b"\n".to_vec());
    assert!(secret_value("-", &mut empty).is_err(), "an empty secret");
}

// ---- M3: a secret survives the secrets file whatever characters it has --------------------------------

#[test]
fn a_secret_with_quotes_hashes_backslashes_or_newlines_survives_the_secrets_file() {
    use super::secrets::{yaml_get, yaml_set};
    let before = "api_user: \"me\"\napi_password: \"\"\n";
    for v in [
        "ab#cd",
        "with \"quotes\"",
        "back\\slash",
        "two\nlines",
        "  spaced  ",
        "",
        "plain",
    ] {
        let text = yaml_set(before, "api_password", v);
        assert_eq!(
            yaml_get(&text, "api_password").as_deref(),
            Some(v),
            "{text}"
        );
        assert_eq!(yaml_get(&text, "api_user").as_deref(), Some("me"));
        assert_eq!(text.lines().count(), 2, "no line injected: {text}");
    }
}

#[test]
fn secrets_files_written_before_read_as_they_did_except_a_hash_inside_a_value() {
    use super::secrets::yaml_get;
    let get = |text: &str| yaml_get(text, "token");
    assert_eq!(get("token: \"abc\" # a comment\n").as_deref(), Some("abc"));
    assert_eq!(get("token: plain # a comment\n").as_deref(), Some("plain"));
    assert_eq!(get("token: plain#x\n").as_deref(), Some("plain#x"));
    assert_eq!(get("token: \"a#b\"\n").as_deref(), Some("a#b"));
    assert_eq!(get("token: 'it''s'\n").as_deref(), Some("it's"));
    assert_eq!(get("# token: no\ntoken: yes\n").as_deref(), Some("yes"));
    assert_eq!(get("token: \"\"\n").as_deref(), Some(""));
    assert_eq!(get("other: 1\n"), None);
}

// ---- M5: a remote backend's node_config rows are written together ------------------------------------

#[test]
fn a_node_config_row_is_signed_at_its_next_version_the_way_set_config_writes_it() {
    use azlin_proto::hrana::Value;
    use azlin_proto::master::MasterKey;
    use azlin_proto::rowsig::{config_msg, config_stmt};
    let m = MasterKey::generate(3);
    let st = config_stmt(&m, "remote_s3:4:endpoint", "https://s3.example", 7, 1_000);
    assert_eq!(
        st.sql,
        "insert or replace into node_config(key, value, version, sig) values(?,?,?,?)"
    );
    assert_eq!(st.args[0], Value::from("remote_s3:4:endpoint"));
    assert_eq!(st.args[1], Value::from("https://s3.example"));
    assert_eq!(st.args[2], Value::Integer(1_000), "now beats version + 1");
    let sig = m.sign_row(&config_msg(
        "remote_s3:4:endpoint",
        "https://s3.example",
        1_000,
    ));
    assert_eq!(st.args[3], Value::from(sig));
    let later = config_stmt(&m, "k", "v", 5_000, 1_000);
    assert_eq!(
        later.args[2],
        Value::Integer(5_001),
        "version + 1 beats an old clock"
    );
    let top = config_stmt(&m, "k", "v", i64::MAX, 1_000);
    assert_eq!(top.args[2], Value::Integer(i64::MAX), "no overflow");
}

#[test]
fn the_remote_backends_rows_are_written_in_one_transaction() {
    for (name, src) in [
        ("mod.rs", include_str!("mod.rs")),
        ("overflow.rs", include_str!("overflow.rs")),
    ] {
        let flat: String = src.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            !flat.contains("ctl.node_config_set(&format!(\"{p}{k}\"), &v).await?;")
                && !flat.contains("ctl.node_config_set(&format!(\"{p}{key}\"), &v).await?;"),
            "{name} writes remote_s3 rows one by one"
        );
    }
}

// ---- M6 / M8 / M10 / L2: the dispatcher -----------------------------------------------------------------

/// The text of the dispatcher arm that starts at `start` in ctl/mod.rs, up to `len` bytes.
fn arm(start: &str, len: usize) -> String {
    let src: String = include_str!("mod.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let i = src.find(start).unwrap_or_else(|| panic!("no arm {start}"));
    src[i..].chars().take(len).collect()
}

#[test]
fn a_block_whose_secrets_were_not_sealed_says_so_and_how_to_seal_them() {
    let a = arm("BlockCmd::Create {", 900);
    assert!(a.contains("Progress::new()"), "{a}");
    assert!(a.contains("block secret-rotate"), "{a}");
}

// `every_mutating_command_asks_once_more_in_live` read a window of seven arms of mod.rs by name
// and passed after a variable was renamed (REVIEW28 C1-TS7); the command table asks for every
// command that changes something, and `command_spec_tests` walks the clap tree both ways.

#[test]
fn creds_and_key_create_are_asked_in_live_and_in_the_audit_trail_before_they_exist() {
    // M13: 12 h read-write and keys of up to a year on any customer bucket
    for (start, len) in [("Cmd::Creds {", 1200), ("KeyCmd::Create {", 2200)] {
        let a = arm(start, len);
        let audit = a
            .find("audited_grant(")
            .unwrap_or_else(|| panic!("{start}: {a}"));
        let made = a
            .find("issue_creds(")
            .or_else(|| a.find("key_create_for("))
            .expect("the grant");
        assert!(audit < made, "{start}: the row comes first: {a}");
    }
}

#[test]
fn creds_mint_from_the_environment_the_document_names() {
    let a = arm("Cmd::Creds {", 500);
    assert!(
        !a.contains("dev::dev_json_path().exists() && env.is_none()"),
        "a running dev stack must not stand in for trial or live: {a}"
    );
    assert!(a.contains("env::Env::of(&e).is_dev()"), "{a}");
}

#[test]
fn the_cert_dispatch_has_no_unreachable_arm() {
    let a = arm("Cmd::Cert { cmd } =>", 2500);
    assert!(!a.contains("unreachable!"), "{a}");
}

// ---- M7: a loop survives a passing failure --------------------------------------------------------------

#[test]
fn a_loop_waits_longer_after_each_failure_and_gives_up_after_thirty_in_a_row() {
    use super::out::loop_wait;
    use std::time::Duration;
    assert_eq!(loop_wait(1), Some(Duration::from_secs(2)));
    assert_eq!(loop_wait(2), Some(Duration::from_secs(4)));
    assert_eq!(
        loop_wait(6),
        Some(Duration::from_secs(60)),
        "capped at a minute"
    );
    assert_eq!(loop_wait(29), Some(Duration::from_secs(60)));
    assert_eq!(loop_wait(30), None, "the loop ends with its error");
}

#[test]
fn the_follow_the_watcher_and_the_verify_loop_keep_going_through_a_turso_blip() {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let ops = flat(include_str!("ops.rs"));
    let follow = &ops[ops.find("pub async fn logs_follow(").unwrap()..];
    let follow = &follow[..follow.find("async fn rollups(").unwrap()];
    // the loops share out::loop_failed: the bounded wait and the JSON `gap` line
    assert!(follow.contains("out::loop_failed("), "{follow}");
    let out_rs = flat(include_str!("out.rs"));
    let failed = &out_rs[out_rs.find("pub fn loop_failed(").unwrap()..];
    let failed = &failed[..failed.find("\n// ----").unwrap_or(failed.len().min(1200))];
    assert!(failed.contains("loop_wait("), "{failed}");
    assert!(
        failed.contains("\"gap\""),
        "a JSON line says the follow is retrying"
    );
    let m = flat(include_str!("mod.rs"));
    let watch = &m[m.find("Cmd::Watch { dry_run, interval } =>").unwrap()..];
    assert!(watch[..2000].contains("loop_failed("), "watch --interval");
    // " Cmd::Verify {": the arm of `azctl verify`, not `ImageCmd::Verify {`
    let verify = &m[m.find(" Cmd::Verify {").unwrap()..];
    assert!(verify[..1500].contains("loop_failed("), "verify --loop");
}

// ---- L4: a new recipient changes the secrets repo only when every file opens -----------------------------

#[test]
fn adding_a_recipient_opens_every_file_before_it_writes_anything() {
    let src: String = include_str!("secrets.rs")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let f = &src[src.find("fn seal_again(").unwrap()..];
    let f = &f[..f.find("fn say_the_list(").unwrap()];
    let first_open = f.find("decrypt_with(").expect("opens the files");
    let first_write = f.find("to.keep(").expect("writes");
    assert!(first_open < first_write, "{f}");
}

// ---- coverage: the views an operator needs (REVIEW-AZCTL-2026-10 "Coverage") --------------------------

fn rows(cols: &[&str], data: Vec<Vec<azlin_proto::hrana::Value>>) -> azlin_proto::hrana::Rows {
    azlin_proto::hrana::Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows: data,
        ..Default::default()
    }
}

#[test]
fn the_audit_trail_reads_every_operator_action_of_its_window_newest_first() {
    use azlin_proto::hrana::Value;
    let q = super::audit::audit_query(
        azlin_proto::units::Days::new(30),
        Some("rollout_"),
        10_000_000,
    );
    assert_eq!(
        q.sql,
        "select id, at, actor, action, detail, key_id, prev_hash, hash, sig from rollout_log where at >= ? and action like ? escape '\\' order by at desc, id desc limit 1001"
    );
    assert_eq!(q.args[0], Value::Integer(10_000_000 - 30 * 86_400));
    assert_eq!(
        q.args[1],
        Value::from("rollout\\_%"),
        "the prefix taken literally"
    );
    let all = super::audit::audit_query(azlin_proto::units::Days::new(7), None, 1_000_000);
    assert!(!all.sql.contains("like"), "{}", all.sql);
    let r = rows(
        &["id", "at", "actor", "action", "detail"],
        vec![
            vec![
                Value::Integer(2),
                Value::Integer(20),
                "ctl".into(),
                "lb-sync".into(),
                "1 creates".into(),
            ],
            vec![
                Value::Integer(1),
                Value::Integer(10),
                "ctl".into(),
                "drives-ban".into(),
                Value::Null,
            ],
        ],
    );
    let keys = std::collections::BTreeMap::new();
    let d = super::audit::audit_doc(&r, azlin_proto::units::Days::new(30), None, &keys);
    assert_eq!(d.entries.len(), 2);
    assert_eq!(d.entries[0].action, "lb-sync");
    assert_eq!(d.entries[1].detail, None);
    assert!(!d.truncated);
    assert_eq!(d.chain, "ok", "rows from before the chain are no break");
    let many: Vec<Vec<Value>> = (0..1001)
        .map(|i| {
            vec![
                Value::Integer(i),
                Value::Integer(i),
                "ctl".into(),
                "x".into(),
                Value::Null,
            ]
        })
        .collect();
    let d = super::audit::audit_doc(
        &rows(&["id", "at", "actor", "action", "detail"], many),
        azlin_proto::units::Days::new(30),
        None,
        &keys,
    );
    assert_eq!(d.entries.len(), super::audit::AUDIT_CAP);
    assert!(d.truncated);
}

#[test]
fn every_banned_drive_shows_its_reason_and_its_graces_end_or_that_it_is_locked() {
    use azlin_proto::hrana::Value;
    let r = rows(
        &[
            "id",
            "bucket",
            "ban_reason",
            "ban_until",
            "bucket_ban_until",
        ],
        vec![
            vec![
                "d_a".into(),
                "d-a".into(),
                "spam".into(),
                Value::Integer(1_000),
                Value::Integer(1_000),
            ],
            vec![
                "d_b".into(),
                "d-b".into(),
                Value::Null,
                Value::Integer(100_000),
                Value::Null,
            ],
        ],
    );
    let d = super::drives::bans_doc(&r, 50_000);
    assert_eq!(d.bans.len(), 2);
    let a = &d.bans[0];
    assert!(a.locked, "its grace is over");
    assert_eq!(a.hours_left, None);
    assert_eq!(a.bucket_ban_until, Some(1_000));
    let b = &d.bans[1];
    assert!(!b.locked);
    assert_eq!(b.hours_left, Some(14), "50 000 s left, rounded up to hours");
    assert_eq!(b.reason, None);
    assert!(super::drives::BANS_SQL.contains("where d.ban_until is not null"));
}

#[test]
fn the_cash_checkouts_waiting_for_their_money_are_listed_and_the_expired_apart() {
    use super::cash::{cash_list, CheckoutFacts};
    let f = |id: &str, created_at: i64| CheckoutFacts {
        id: id.into(),
        status: "awaiting_cash".into(),
        method: "cash".into(),
        tier: "1TB".into(),
        months: 12,
        amount_cents: 1188,
        created_at,
        vat_country: Some("DE".into()),
    };
    let now = 100 * 86_400;
    let d = cash_list(vec![f("ck_old", 0), f("ck_new", 90 * 86_400)], now);
    assert_eq!(d.waiting.len(), 1);
    assert_eq!(d.waiting[0].checkout_id, "ck_new");
    assert_eq!(
        d.waiting[0].expires_at,
        150 * 86_400,
        "60 days after it was made"
    );
    assert_eq!(d.expired.len(), 1);
    assert_eq!(d.expired[0].status, "expired");
    assert_eq!(d.waiting_cents, 1188, "only what may still arrive");
    assert!(super::cash::CASH_LIST_SQL.contains("method = 'cash' and status = 'awaiting_cash'"));
}

// ---- RCONTROL17 RC25: certificate rows are signed at their next version ------------------------------

#[test]
fn every_certificate_row_azctl_writes_is_signed_at_its_next_version() {
    use azlin_proto::hrana::Value;
    use azlin_proto::keys::BoxKey;
    use azlin_proto::master::MasterKey;
    use azlin_proto::rowsig::{tls_cert_msg, tls_domain_cert_msg};
    let text = |v: &Value| match v {
        Value::Text(s) => s.clone(),
        other => panic!("not text: {other:?}"),
    };
    let m = MasterKey::generate(2);
    let k = BoxKey::generate();
    let block = super::signed::Signed::for_test(azlin_proto::control::Block {
        id: 1,
        name: "b1".into(),
        endpoint: String::new(),
        box_pubkey: k.public_b64(),
        k: 2,
        m: 1,
        created_at: 0,
        backend: "local".into(),
    });
    let mut versions = std::collections::BTreeMap::new();
    versions.insert((1i64, String::new()), 5_000i64);
    let signer = super::cert::CertSigner {
        master: m.clone(),
        now: 1_000,
        versions,
    };
    let st = super::cert::seal_rows(&signer, std::slice::from_ref(&block), "CHAIN", "KEY", 9_999)
        .unwrap();
    assert!(st[0].sql.contains("version, sig"), "{}", st[0].sql);
    assert_eq!(
        st[0].args[4],
        Value::Integer(5_001),
        "the stored version + 1 beats an old clock"
    );
    let sealed = text(&st[0].args[2]);
    assert_eq!(
        text(&st[0].args[5]),
        m.sign_row(&tls_cert_msg(1, "CHAIN", &sealed, 9_999, 5_001))
    );
    let st = super::cert::seal_domain_rows(&signer, &[block], "f.example", "CHAIN", "KEY", 9_999)
        .unwrap();
    assert!(st[0].sql.contains("tls_domain_certs") && st[0].sql.contains("version, sig"));
    assert_eq!(
        st[0].args[5],
        Value::Integer(1_000),
        "no row yet: the clock"
    );
    let sealed = text(&st[0].args[3]);
    assert_eq!(
        text(&st[0].args[6]),
        m.sign_row(&tls_domain_cert_msg(
            1,
            "f.example",
            "CHAIN",
            &sealed,
            9_999,
            1_000
        ))
    );
    assert_ne!(
        tls_domain_cert_msg(1, "f.example", "C", "K", 1, 1),
        tls_domain_cert_msg(1, "g.example", "C", "K", 1, 1),
        "the domain is signed too"
    );
}

#[test]
fn a_drive_shows_its_pick_ups_and_how_many_recovery_keys_it_has_never_a_key() {
    use azlin_proto::hrana::Value;
    let c = rows(
        &["claims", "until"],
        vec![vec![Value::Integer(2), Value::Integer(5_000)]],
    );
    let claims = super::incident::claims_of(&c).unwrap();
    assert_eq!((claims.used, claims.max, claims.until), (2, 3, Some(5_000)));
    assert!(super::incident::claims_of(&rows(&["claims", "until"], vec![])).is_none());
    let k = rows(
        &["n", "newest"],
        vec![vec![Value::Integer(2), Value::Integer(86_400)]],
    );
    let r = super::incident::recovery_of(&k, true);
    assert_eq!(
        (r.count, r.legacy, r.newest_created_at),
        (2, true, Some(86_400))
    );
    let none = super::incident::recovery_of(
        &rows(&["n", "newest"], vec![vec![Value::Integer(0), Value::Null]]),
        false,
    );
    assert_eq!((none.count, none.newest_created_at), (0, None));
}

#[test]
fn every_nodes_turso_token_shows_when_it_ends_in_use_and_sealed_next() {
    use azlin_proto::hrana::Value;
    let day = 86_400;
    let nodes = vec![
        (1, "n1".to_string()),
        (2, "n2".to_string()),
        (3, "n3".to_string()),
    ];
    let sealed = rows(
        &["node_id", "not_after"],
        vec![vec![Value::Integer(1), Value::Integer(40 * day)]],
    );
    let status = rows(
        &["node_id", "token_until"],
        vec![
            vec![Value::Integer(1), Value::Integer(10 * day)],
            vec![Value::Integer(2), Value::Integer(3 * day)],
        ],
    );
    let t = super::secrets::node_tokens_of(&nodes, &sealed, &status, day);
    assert_eq!(t.len(), 3);
    assert_eq!(t[0].node, "n1");
    assert_eq!(t[0].in_use_until, Some(10 * day));
    assert_eq!(t[0].next_until, Some(40 * day));
    assert_eq!(t[0].days_left, Some(9), "of the token in use");
    assert_eq!(t[1].next_until, None, "no renewal sealed yet");
    assert_eq!(t[1].days_left, Some(2));
    assert_eq!(
        (t[2].in_use_until, t[2].days_left),
        (None, None),
        "it reported none"
    );
}

#[test]
fn the_daily_renewal_job_is_found_where_cert_schedule_writes_it() {
    let st = super::cert::schedule_state("/home/op", "trial", true, |p| {
        p.ends_with("Library/LaunchAgents/io.azlin.cert-renew.trial.plist")
    });
    assert!(st.installed, "{st:?}");
    assert!(st.file.ends_with("io.azlin.cert-renew.trial.plist"));
    let none = super::cert::schedule_state("/home/op", "trial", false, |_| false);
    assert!(!none.installed);
    assert!(none.file.contains(".config/systemd/user/"), "{}", none.file);
}

#[test]
fn the_runtime_knobs_are_listed_and_a_sealed_value_shows_only_its_size() {
    use azlin_proto::hrana::Value;
    let r = rows(
        &["key", "value", "version", "signed"],
        vec![
            vec![
                "delete_rate_per_10s".into(),
                "2000".into(),
                Value::Integer(5),
                Value::Integer(1),
            ],
            vec![
                "remote_s3:4:secret_sealed".into(),
                "c2VjcmV0".into(),
                Value::Integer(6),
                Value::Integer(1),
            ],
            vec![
                "failover_domain".into(),
                "".into(),
                Value::Integer(7),
                Value::Integer(0),
            ],
        ],
    );
    let d = super::control::config_list(&r);
    assert_eq!(d.knobs.len(), 3);
    assert_eq!(d.knobs[0].value.as_deref(), Some("2000"));
    assert!(d.knobs[0].signed);
    assert_eq!(d.knobs[1].value, None, "never a sealed value");
    assert_eq!(d.knobs[1].sealed_bytes, Some(8));
    assert!(!d.knobs[2].signed, "an unsigned row: the nodes refuse it");
}

#[test]
fn the_drive_pool_shows_its_ready_slots_per_tier_and_the_oldest_day() {
    use azlin_proto::hrana::Value;
    let r = rows(
        &["tier", "slots", "oldest"],
        vec![
            vec!["100GB".into(), Value::Integer(12), Value::Integer(20_000)],
            vec!["1TB".into(), Value::Integer(0), Value::Null],
        ],
    );
    let p = super::connections::pool_of(&r);
    assert_eq!(p[0].tier, "100GB");
    assert_eq!(p[0].slots, 12);
    assert_eq!(
        p[0].oldest_at.map(azlin_proto::units::UnixSecs::get),
        Some(20_000 * 86_400),
        "a pool day is unix days"
    );
    assert_eq!(p[1].oldest_at, None);
}

#[test]
fn the_cold_archive_shows_per_block_what_is_out_and_what_waits_for_its_upload() {
    use azlin_proto::hrana::Value;
    let r = rows(
        &["block_id", "bundles", "bytes", "pending", "last_upload"],
        vec![vec![
            Value::Integer(1),
            Value::Integer(30),
            Value::Integer(9_000_000),
            Value::Integer(2),
            Value::Integer(1_759_000_000),
        ]],
    );
    let blocks = vec![(1, "b1".to_string())];
    let c = super::ops::cold_of(&r, &blocks);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].block, "b1");
    assert_eq!((c[0].bundles, c[0].bytes, c[0].pending), (30, 9_000_000, 2));
    assert_eq!(c[0].last_upload_at, Some(1_759_000_000));
}

// ---- D1: one way to send a signed S3 request ---------------------------------------------------------

#[test]
fn azctls_signed_requests_go_through_azinits_sender_with_the_same_answers() {
    let bad = || azlin_proto::s3req::SignedRequest {
        method: "B@D".into(),
        url: "http://127.0.0.1:9/x".into(),
        headers: vec![],
        body: vec![],
    };
    let http = super::http::shared();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (text, any, ours) = rt.block_on(async {
        (
            azinit::util::http::send_signed(&http, bad())
                .await
                .unwrap_err(),
            azinit::util::http::send_signed_any(&http, bad())
                .await
                .unwrap_err(),
            super::testing::send(&http, bad()).await.unwrap_err(),
        )
    });
    assert_eq!(
        text,
        any.to_string(),
        "the text of the one implementation's error"
    );
    assert_eq!(ours.to_string(), any.to_string());
    let src = include_str!("testing/mod.rs");
    assert!(
        src.contains("send_signed_any("),
        "testing::send is azinit's sender"
    );
}

// ---- LANE-3-2: block placement of a block with no parity of its own ------------------------------------

fn block_km(k: u32, m: u32) -> azlin_proto::control::Block {
    azlin_proto::control::Block {
        id: 1,
        name: "b1".into(),
        endpoint: "http://127.0.0.1:9001".into(),
        box_pubkey: String::new(),
        k,
        m,
        created_at: 1_759_000_000,
        backend: "local".into(),
    }
}

/// Server `id` of block 1 at `slot`, in datacenter `dc` (none: not recorded).
fn at(id: i64, slot: u32, dc: Option<&str>) -> super::signed::Signed<azlin_proto::control::Node> {
    super::signed::Signed::for_test(azlin_proto::control::Node {
        datacenter: dc.map(String::from),
        ..(*node(id, 1, slot, &format!("n{id}"))).clone()
    })
}

/// A cluster is a 1+0 block with one slot that further servers join past. `block placement` printed
/// the slot verdict of it: "does NOT survive the loss of one datacenter: a 1+0 block has no parity"
/// for six servers in three datacenters, where the watcher (dc_loss_claim, P2-2) makes no such
/// claim. The document and the text now say what the claim says.
#[test]
fn lane_3_2_a_block_without_parity_in_three_datacenters_is_not_said_to_lose_data_with_one() {
    let b = block_km(1, 0);
    let nodes: Vec<_> = (0..6)
        .map(|i| {
            at(
                i + 1,
                u32::try_from(i).unwrap(),
                Some(["dc-a", "dc-b", "dc-c"][usize::try_from(i % 3).unwrap()]),
            )
        })
        .collect();
    let d = super::fleet::placement_doc(&b, &nodes, true);
    assert_eq!(
        d.dc_loss_claim, None,
        "three datacenters: the map's own rule decides"
    );
    assert_eq!(
        d.dc_loss_claim,
        azlin_proto::control::dc_loss_claim(&b, &nodes)
    );
    assert!(
        !d.warnings.iter().any(|w| w.contains("does NOT survive")),
        "{:?}",
        d.warnings
    );
    assert!(
        d.verdict.contains("6 server(s) in 3 datacenter(s)") && d.verdict.contains("no claim"),
        "{}",
        d.verdict
    );
    let text = super::fleet::placement_text(&d);
    assert!(
        text.contains("survives the loss of one datacenter: no claim"),
        "{text}"
    );
    assert!(
        !text.contains("one piece of every chunk per slot"),
        "{text}"
    );
    // the claim is in the document a consumer reads, as null
    let v = serde_json::to_value(&d).unwrap();
    assert!(
        v["dc_loss_claim"].is_null() && v.get("dc_loss_claim").is_some(),
        "{v}"
    );
}

/// Fewer than three datacenters among the servers of such a block certainly cannot survive the
/// loss of one: the warning stays, in the claim's words and not the slot's.
#[test]
fn lane_3_2_a_block_without_parity_in_two_datacenters_is_said_to_lose_data_with_one() {
    let b = block_km(1, 0);
    let nodes = vec![
        at(1, 0, Some("dc-a")),
        at(2, 1, Some("dc-a")),
        at(3, 2, Some("dc-b")),
    ];
    let d = super::fleet::placement_doc(&b, &nodes, true);
    assert_eq!(d.dc_loss_claim, Some(false));
    assert!(
        d.warnings
            .iter()
            .any(|w| w.contains("does NOT survive") && w.contains("3 server(s) in 2 datacenter(s)")),
        "{:?}",
        d.warnings
    );
    assert!(
        !d.verdict.contains("losing any piece loses data"),
        "the slot layout's sentence is no statement about a cluster: {}",
        d.verdict
    );
    assert!(super::fleet::placement_text(&d).contains("survives the loss of one datacenter: NO"));
}

/// A server whose datacenter is not recorded makes no claim either way, and says which.
#[test]
fn lane_3_2_a_server_without_a_datacenter_makes_a_block_without_parity_claim_nothing() {
    let b = block_km(1, 0);
    let nodes = vec![
        at(1, 0, Some("dc-a")),
        at(2, 1, None),
        at(3, 2, Some("dc-b")),
    ];
    let d = super::fleet::placement_doc(&b, &nodes, true);
    assert_eq!(d.dc_loss_claim, None);
    assert!(
        !d.warnings.iter().any(|w| w.contains("does NOT survive")),
        "{:?}",
        d.warnings
    );
    assert!(
        d.verdict.contains("n2") && d.verdict.contains("sync-datacenters"),
        "{}",
        d.verdict
    );
}

/// A block with parity is judged by its slots as before: two of three pieces in one datacenter
/// lose a chunk with that datacenter, and the claim is the same answer.
#[test]
fn lane_3_2_a_block_with_parity_is_still_judged_by_its_slots() {
    let b = block_km(2, 1);
    let nodes = vec![
        at(1, 0, Some("dc-a")),
        at(2, 1, Some("dc-a")),
        at(3, 2, Some("dc-b")),
    ];
    let d = super::fleet::placement_doc(&b, &nodes, true);
    assert!(!d.survives_datacenter_loss);
    assert_eq!(d.dc_loss_claim, Some(false));
    assert!(
        d.warnings.iter().any(|w| w.contains("does NOT survive")),
        "{:?}",
        d.warnings
    );
    let spread = vec![
        at(1, 0, Some("dc-a")),
        at(2, 1, Some("dc-b")),
        at(3, 2, Some("dc-c")),
    ];
    let ok = super::fleet::placement_doc(&b, &spread, true);
    assert!(ok.survives_datacenter_loss && ok.dc_loss_claim == Some(true));
    assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    assert!(super::fleet::placement_text(&ok).contains("one piece of every chunk per slot"));
}
