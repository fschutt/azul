//! The pair tests of the interfaces that carry files and settings between init and the programs it
//! starts (ARCH28 RF28; REVIEW28 X-AR4-1 to X-AR4-5): the hand-over directory, the node.toml
//! requests, the firewall's peers, node.toml itself, the log ring, DHCP, `mkfs` and the children.
//! Each drives the REAL producer of an interface against its REAL consumer (the functions the
//! binaries call, taking the directory of the test instead of the one under `/run/azlin`), and
//! says in its comment which change to either half it was seen to fail on: the changes were
//! reasoned through when the test was written, and are the ones the RUN step applies by hand
//! (round 30 writes tests blind).
//!
//! The names are the ones `azlin_proto::interfaces::INTERFACES` lists. `init/` is Linux-only, and
//! every one of these calls it, so the module is compiled for Linux test builds only
//! (`contract/mod.rs`).

use std::time::Duration;

use azlin_proto::approval::{
    approval_key_from_seed, approver_public_key, sign_activation, sign_approvers_device,
    sign_approvers_release, statement, ApproverSet, ListRow, APPROVERS_FORMAT,
};
use azlin_proto::image::{Artifact, Channel, CoveredProfile, ImageManifest, FORMAT};
use azlin_proto::relkey::{fixture, Purpose, ReleaseKey};

// ---- next-dir: the hand-over of an upgrade ----------------------------------------------------

/// The release keys of the tests: two, since the genesis approver list needs both, and their
/// public halves as node.toml and the image carry them.
fn release_keys() -> (ReleaseKey, ReleaseKey, Vec<String>) {
    let (a, a_public) = fixture(Purpose::Release, 7);
    let (b, b_public) = fixture(Purpose::Release, 9);
    let keys = vec![a_public, b_public];
    (a, b, keys)
}

/// A release image as the control database serves it, ready to be handed over: the kernel, the
/// signed manifest and its signature, the phone approvals (a stale one for another version first,
/// then the right one, signed by a phone only the SECOND approver list names) and the approver
/// chain of two lists (the manifest asks for list 2, so a hand-over that loses the second row is
/// refused).
struct Image {
    kernel: Vec<u8>,
    manifest: Vec<u8>,
    sig: String,
    approvals: Vec<String>,
    lists: Vec<ListRow>,
}

fn release_image(version: &str, a: &ReleaseKey, b: &ReleaseKey) -> Image {
    let kernel = format!("the kernel of {version}").into_bytes();
    let m = ImageManifest {
        format: FORMAT.into(),
        image_slug: "generic-x86-v1".into(),
        version: version.into(),
        arch: "x86".into(),
        cpu_baseline: "v1".into(),
        commit: "c".into(),
        source_date_epoch: 1,
        inputs: Default::default(),
        channel: Channel::Release,
        approvers_min: 2,
        trust: None,
        floor: Some("v1".into()),
        min_from: None,
        drivers: vec!["virtio-pci".into()],
        firmware: vec![],
        profiles: vec![CoveredProfile {
            slug: "qemu-x86-v1-virtio".into(),
            devices_sha256: "0".repeat(64),
        }],
        artifacts: vec![Artifact::of("kernel", &kernel)],
    };
    let manifest = m.to_bytes();
    let sig = azlin_proto::image::sign_image(a, &manifest);
    // the approver chain: list 1 signed by both release keys; list 2 on top of it, signed by one
    // release key and by the phone of list 1, adds a second phone
    let key = |seed: u8| approval_key_from_seed([seed; 32]).expect("an approval key");
    let (phone1, phone2) = (key(5), key(6));
    let doc1 = format!(
        "{APPROVERS_FORMAT}\nseq=1\nprev_sha256=none\napprover=phone-1 p256-ecdsa {} 1 first\n",
        approver_public_key(&phone1)
    );
    let sigs1 = format!(
        "{}{}",
        sign_approvers_release(a, &doc1),
        sign_approvers_release(b, &doc1)
    );
    let set1 = ApproverSet::parse(&doc1).expect("list 1 reads");
    let doc2 = format!(
        "{APPROVERS_FORMAT}\nseq=2\nprev_sha256={}\napprover=phone-1 p256-ecdsa {} 1 first\napprover=phone-2 p256-ecdsa {} 2 second\n",
        set1.sha256(),
        approver_public_key(&phone1),
        approver_public_key(&phone2)
    );
    let sigs2 = format!(
        "{}{}",
        sign_approvers_release(a, &doc2),
        sign_approvers_device(&phone1, "phone-1", &doc2)
    );
    let key_id = a.key_id();
    let approval = |for_version: &str| {
        sign_activation(
            &phone2,
            &statement(&[
                ("image_slug", m.image_slug.clone()),
                ("version", for_version.to_string()),
                ("arch", m.arch.clone()),
                ("channel", "release".into()),
                ("floor", "v1".into()),
                ("manifest_sha256", ImageManifest::sha256_of(&manifest)),
                ("image_sig_key_id", key_id.clone()),
                ("not_after", "1000".into()),
                ("nonce", "0".repeat(64)),
                ("created", "1".into()),
                ("expires", "121".into()),
                ("requester", "mac".into()),
                ("approver", "phone-2".into()),
                ("approver_set", "2".into()),
                ("method", "face".into()),
                ("tier", "strong".into()),
                ("approved_at", "5".into()),
            ]),
        )
    };
    Image {
        kernel,
        approvals: vec![approval("v0.1"), approval(version)],
        lists: vec![
            ListRow {
                seq: 1,
                doc: doc1,
                sigs: sigs1,
            },
            ListRow {
                seq: 2,
                doc: doc2,
                sigs: sigs2,
            },
        ],
        manifest,
        sig,
    }
}

/// The interface `next-dir` (REVIEW28 B7-1 class, ARCH28 RF28 / AR4-1): the REAL producer in s3d
/// (`leave_in`, which `stage` calls after its checks, and `ready_in`, which `apply` calls) against
/// the REAL consumer in init (`pending_handoff_in`, then `verify_handover`, the checks `stage_and_load`
/// makes before it writes a slot), in a directory of the test's own; and the refusal that goes the
/// other way (`record_failure_in` against `take_failure_in`). What s3d left is what init takes: the
/// kernel byte for byte, the manifest under its signature, BOTH phone approvals and BOTH approver
/// lists (the manifest asks for list 2 and the right approval is the second of two), and the
/// downgrade permission only when s3d has one for this version - a permission an earlier
/// hand-over left does not carry over. The `ready` file names the version, and init refuses a
/// version that is not the signed manifest's. Mutation checks, written down for the RUN step:
/// write only the first approval in `leave_in` (the right one is the second: check 7 fails), drop
/// the `None => remove_file` arm of the permission (the stale permission lifts the floor in step
/// 5), write the manifest's signature under another name (`verify_handover` cannot read it), or
/// write `ready` with a different version than the plan's (step 4).
#[test]
fn next_dir_pair() {
    use crate::contract::files::next;
    use crate::init::upgrade::{
        pending_handoff_in, record_failure_in, verify_handover, EspEvidence, Machine,
    };
    use crate::s3d::upgrade::{leave_in, ready_in, take_failure_in, Leave};
    use azlin_proto::profile::{Arch, CpuLevel, PciFunction};
    use azlin_proto::release::HandoverFloor;
    use azlin_proto::units::UnixSecs;

    let (a, b, keys) = release_keys();
    let dir = tempfile::tempdir().expect("a temp dir");
    let machine = Machine {
        arch: Some(Arch::X86),
        cpu: Some(CpuLevel::V2),
        pci: Some(vec![PciFunction {
            class: "0x020000".into(),
            driver: Some("virtio-pci".into()),
        }]),
    };
    let open = EspEvidence {
        floor: HandoverFloor::Open,
        signed_floor: None,
        approvers: None,
    };
    let leave = |img: &Image, permission: Option<&str>| {
        leave_in(
            dir.path(),
            &Leave {
                kernel: &img.kernel,
                manifest: &img.manifest,
                sig: &img.sig,
                approvals: &img.approvals,
                lists: &img.lists,
                permission,
            },
        )
    };
    let check = |version: &str, running: &str| {
        verify_handover(
            dir.path(),
            version,
            &keys,
            running,
            &open,
            &machine,
            true,
            UnixSecs::new(100),
        )
    };

    // 1. a release image on a node that runs the one before: what s3d left is what init takes
    let v3 = release_image("v3", &a, &b);
    leave(&v3, None).expect("s3d leaves the hand-over");
    assert_eq!(pending_handoff_in(dir.path()), None, "no ready yet");
    ready_in(dir.path(), "v3").expect("s3d says ready");
    let version = pending_handoff_in(dir.path()).expect("init sees the ready file");
    assert_eq!(version, "v3");
    let ok = check(&version, "v2").expect("init takes what s3d left");
    assert_eq!(ok.kernel, v3.kernel, "the kernel, byte for byte");
    assert_eq!(
        ok.approvers.as_ref().map(|s| s.seq),
        Some(2),
        "the chain s3d left reaches its second list"
    );
    assert_eq!(ok.signed_floor.as_deref(), Some("v1"));

    // 2. the ready file names the version: init refuses a version the signed manifest is not
    ready_in(dir.path(), "v4").expect("s3d says ready for another version");
    let named = pending_handoff_in(dir.path()).expect("init sees it");
    let why = check(&named, "v2").unwrap_err();
    assert!(
        why.contains("v4") && why.contains("v3"),
        "init names both versions: {why}"
    );

    // 3. an older release than the node runs: refused without the operator's permission ...
    let old = release_image("v2.9", &a, &b);
    leave(&old, None).expect("s3d leaves the older image");
    let why = check("v2.9", "v3").unwrap_err();
    assert!(why.contains("check 3") && why.contains("below"), "{why}");
    //    ... and taken with the permission s3d left beside it
    let permission = azlin_proto::release::sign_downgrade(&a, "v2.9");
    leave(&old, Some(&permission)).expect("s3d leaves the permission");
    assert!(dir.path().join(next::DOWNGRADE).is_file());
    check("v2.9", "v3").expect("the permission s3d left lifts the floor");

    // 4. the next hand-over has none: the file goes, the permission does not carry over
    leave(&old, None).expect("s3d leaves the image again, with no permission");
    assert!(!dir.path().join(next::DOWNGRADE).exists());
    let why = check("v2.9", "v3").unwrap_err();
    assert!(why.contains("below"), "{why}");

    // 5. init's refusal travels back whole, once, and takes `ready` away
    ready_in(dir.path(), "v2.9").expect("ready");
    record_failure_in(dir.path(), "check 3: v2.9 is below v3");
    assert_eq!(
        pending_handoff_in(dir.path()),
        None,
        "init took ready away, so its loop does not try again"
    );
    assert_eq!(
        take_failure_in(dir.path()).as_deref(),
        Some("check 3: v2.9 is below v3")
    );
    assert_eq!(take_failure_in(dir.path()), None, "s3d takes it once");

    // 6. a `ready` that is no regular file (s3d runs as another user, and the directory is its
    //    own) is refused and answered, not followed
    let elsewhere = dir.path().join("elsewhere");
    std::fs::write(&elsewhere, "v9").expect("written");
    std::os::unix::fs::symlink(&elsewhere, dir.path().join(next::READY)).expect("a link");
    assert_eq!(
        pending_handoff_in(dir.path()),
        None,
        "a link is no hand-over"
    );
    let said = take_failure_in(dir.path()).expect("init answered with a refusal");
    assert!(said.contains(next::READY), "{said}");
    assert!(
        !dir.path().join(next::READY).exists(),
        "the planted link is gone"
    );
}

// ---- config-dir: s3d's requests to change node.toml, init's answers ---------------------------

/// A node.toml of node 7 as an ESP holds it.
fn node_toml_text(extra: &str) -> String {
    format!(
        "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n{extra}"
    )
}

/// The interface `config-dir`: the REAL producer in s3d (`persist` with `Persist::Init`, which
/// admin-token rotation, `POST /admin/master-keys`, `/admin/vswitch`, `/admin/firewall` and the
/// control token's renewal go through) against the REAL consumer in init (`answer_in`, the function
/// `answer_node_toml_changes` calls: the sweep of the directory, the refusal for a node.toml that
/// is not the ESP's, `answer_requests`, which rewrites the node.toml of the ESP and the one in
/// `/run/azlin`, the rights of init's copy and the site's release - the files, the copy and the
/// release are the test's own, where init mounts disks), in a
/// directory of the test's own, on the virtual clock of tokio so s3d's 30 s wait for an answer
/// costs nothing. What s3d asks for is what both node.toml files hold afterwards, key for key; the
/// words of a refusal reach s3d whole (the operator reads them); an entry s3d planted in the
/// directory is swept and never answered; a target that does not take the write is named in the
/// answer; and a request init never answers is taken back by s3d at its deadline, so a late init
/// does not apply it. Mutation checks, written down for the RUN step: have `answer_requests` name
/// its answer `<id>.ok` (step 1 ends with "init did not answer"), have `ask_init` name the request
/// `<id>.req` (init never sees one: the loop of the round gives up), drop `sweep_non_regular` from
/// the round (a `planted.failed` answer appears in step 4), or have `refusal` give the fw_cfg words
/// for the metadata service (step 3).
#[tokio::test(start_paused = true)]
async fn config_dir_pair() {
    use crate::init::config::{answer_in, changes_pending_in, refusal, ChangeSite, Source};
    use crate::s3d::admin::{
        persist, AdminError, ConfigRequest, Files, FirewallChange, Persist, VswitchChange,
    };
    use azlin_proto::node_toml::{NodeToml, Vswitch};
    use std::path::PathBuf;

    /// The machine under init's answering: the files it writes are the test's own, and what it
    /// is asked to do is counted.
    struct Site {
        files: Vec<PathBuf>,
        kept: usize,
        released: usize,
    }
    impl ChangeSite for Site {
        fn targets(&mut self) -> Result<Files, String> {
            Ok(Files {
                of_this_release: self.files.clone(),
                of_others: vec![],
            })
        }
        fn keep_copy(&mut self) {
            self.kept += 1;
        }
        fn release(&mut self) {
            self.released += 1;
        }
    }

    let root = tempfile::tempdir().expect("a temp dir");
    let requests = root.path().join("config");
    std::fs::create_dir(&requests).expect("the request directory");
    // the two node.toml init writes: the booted ESP's and the copy in /run/azlin
    let targets: Vec<PathBuf> = ["esp", "run"]
        .iter()
        .map(|name| {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).expect("a directory");
            let file = dir.join("node.toml");
            std::fs::write(&file, node_toml_text("")).expect("a node.toml");
            file
        })
        .collect();
    let texts = |of: &[PathBuf]| -> Vec<Vec<u8>> {
        of.iter()
            .map(|t| std::fs::read(t).expect("node.toml reads"))
            .collect()
    };
    let read_all = |of: &[PathBuf]| -> Vec<NodeToml> {
        of.iter()
            .map(|t| {
                NodeToml::parse(&std::fs::read_to_string(t).expect("node.toml reads"))
                    .expect("what init wrote parses as a node.toml")
            })
            .collect()
    };
    let ask = Persist::Init(requests.clone());
    let entries = |dir: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("the directory reads")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    };

    // one round of init's loop: the question its main loop asks (once the request `id` is there),
    // then the worker's job - init's own `answer_in`, with the files of the test as its targets.
    // Mutation checks: take `sweep_non_regular`, the refusal or `keep_copy` out of `answer_in` and
    // steps 3 to 5 of this test (and `kept` below) fail.
    let round = |id: &'static str, source: Option<Source>, targets: Vec<PathBuf>| {
        let requests = requests.clone();
        async move {
            let mut looks = 0;
            while !(changes_pending_in(&requests) && requests.join(format!("{id}.json")).exists()) {
                assert!(looks < 100, "s3d left no request that init sees");
                looks += 1;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let mut site = Site {
                files: targets,
                kept: 0,
                released: 0,
            };
            let answered = answer_in(&requests, source, &mut site);
            // init's copy gets its rights once the requests were answered on files, and the site is
            // let go of; a change refused whole for its source touches no disk at all
            match refusal(source) {
                None => assert_eq!(
                    (site.kept, site.released),
                    (1, 1),
                    "{id}: init's copy kept and the site let go of"
                ),
                Some(_) => assert_eq!(
                    (site.kept, site.released),
                    (0, 0),
                    "{id}: a refused change touched the disks"
                ),
            }
            answered
        }
    };

    // 1. every key s3d changes at runtime, in one request: both node.toml files hold it
    let vswitch = Vswitch {
        vlan_id: 4000,
        address: "10.42.0.13/24".into(),
        mtu: 1400,
        iface: None,
    };
    let all = ConfigRequest {
        id: "r1".into(),
        admin_token_sha256: Some("AB".repeat(32)),
        admin_token_set_at: Some(1_790_000_000),
        master_keys: Some(vec!["g0:AAAA".into(), "g1:BBBB".into()]),
        control_token: Some("t2".into()),
        vswitch: Some(VswitchChange::Set(vswitch.clone())),
        firewall: Some(FirewallChange {
            enabled: true,
            admin_from: Some(vec!["198.51.100.0/24".into()]),
        }),
    };
    let (asked, answered) = tokio::join!(
        persist(&ask, &all),
        round("r1", Some(Source::Esp), targets.clone())
    );
    assert_eq!(asked, Ok(()));
    assert_eq!(answered, 1);
    for n in read_all(&targets) {
        assert_eq!(
            n.admin_token_sha256,
            Some("ab".repeat(32)),
            "kept lower case"
        );
        assert_eq!(n.admin_token_set_at, Some(1_790_000_000));
        assert_eq!(n.master_keys, ["g0:AAAA", "g1:BBBB"]);
        assert_eq!(n.control_token.expose(), "t2");
        assert_eq!(n.vswitch, Some(vswitch.clone()));
        assert!(n.firewall.enabled);
        assert_eq!(n.firewall.admin_from, ["198.51.100.0/24"]);
        assert_eq!(n.node_id, 7, "the rest of node.toml stays");
    }
    assert_eq!(
        entries(&requests),
        Vec::<String>::new(),
        "the request, which holds the control token, and the answer are gone"
    );

    // 2. the section removed, the firewall switched off with its list kept
    let remove = ConfigRequest {
        id: "r2".into(),
        vswitch: Some(VswitchChange::Remove),
        firewall: Some(FirewallChange {
            enabled: false,
            admin_from: None,
        }),
        ..Default::default()
    };
    let (asked, _) = tokio::join!(
        persist(&ask, &remove),
        round("r2", Some(Source::Esp), targets.clone())
    );
    assert_eq!(asked, Ok(()));
    for n in read_all(&targets) {
        assert_eq!(n.vswitch, None);
        assert!(!n.firewall.enabled);
        assert_eq!(
            n.firewall.admin_from,
            ["198.51.100.0/24"],
            "None keeps the list"
        );
        assert_eq!(n.admin_token_sha256, Some("ab".repeat(32)));
    }

    // 3. a node.toml that did not come from the ESP is not changed: init says why, in words the
    //    operator reads, and writes nothing
    for (source, word) in [
        (Some(Source::FwCfg), "fw_cfg"),
        (Some(Source::Metadata), "metadata service"),
        (None, "no node.toml"),
    ] {
        let before = texts(&targets);
        let change = ConfigRequest {
            id: "r3".into(),
            admin_token_set_at: Some(5),
            ..Default::default()
        };
        let (asked, _) = tokio::join!(persist(&ask, &change), round("r3", source, targets.clone()));
        let Err(AdminError::CannotPersist(why)) = asked else {
            panic!("{source:?}: a refusal, got {asked:?}");
        };
        assert_eq!(
            Some(why.as_str()),
            refusal(source),
            "the words reach s3d whole"
        );
        assert!(why.contains(word), "{source:?}: {why}");
        assert_eq!(texts(&targets), before, "{source:?}: nothing was written");
    }

    // 4. what s3d planted in the directory is swept, never answered (init is root, s3d is not)
    let outside = root.path().join("outside");
    std::fs::write(&outside, "keep").expect("a file outside");
    std::os::unix::fs::symlink(&outside, requests.join("planted.json")).expect("a link");
    let change = ConfigRequest {
        id: "r4".into(),
        admin_token_set_at: Some(6),
        ..Default::default()
    };
    let (asked, answered) = tokio::join!(
        persist(&ask, &change),
        round("r4", Some(Source::Esp), targets.clone())
    );
    assert_eq!(asked, Ok(()));
    assert_eq!(answered, 1, "the planted link is not a request");
    assert_eq!(
        entries(&requests),
        Vec::<String>::new(),
        "no answer for what was planted"
    );
    assert_eq!(std::fs::read(&outside).expect("reads"), b"keep");
    for n in read_all(&targets) {
        assert_eq!(n.admin_token_set_at, Some(6));
    }

    // 5. a target that does not take the write: the answer names it
    let gone = root.path().join("gone").join("node.toml");
    let change = ConfigRequest {
        id: "r5".into(),
        admin_token_set_at: Some(7),
        ..Default::default()
    };
    let (asked, _) = tokio::join!(
        persist(&ask, &change),
        round("r5", Some(Source::Esp), vec![gone.clone()])
    );
    let Err(AdminError::CannotPersist(why)) = asked else {
        panic!("a target that does not read is a failure, got {asked:?}");
    };
    assert!(why.contains(&gone.display().to_string()), "{why}");

    // 6. init never answers: s3d takes its request back at its deadline
    let lost = ConfigRequest {
        id: "r6".into(),
        admin_token_set_at: Some(8),
        ..Default::default()
    };
    let Err(AdminError::CannotPersist(why)) = persist(&ask, &lost).await else {
        panic!("no answer is a failure");
    };
    assert_eq!(why, "init did not answer");
    assert!(
        !changes_pending_in(&requests),
        "the request is taken back, so a late init does not apply it"
    );
}

// ---- firewall-peers: the block's peers for init's firewall, init's status for s3d --------------

/// A node row of the control snapshot: its public IPv4 (none: not known), the address the others
/// dial it at.
fn peer_node(id: i64, ipv4: Option<&str>, cluster_addr: &str) -> azlin_proto::control::Node {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "block_id": 1,
        "slot": id,
        "name": format!("n{id}"),
        "sign_pubkey": "",
        "box_pubkey": "",
        "cluster_addr": cluster_addr,
        "public_url": format!("https://n{id}.s3.azlin.io"),
        "created_at": 0,
        "ipv4": ipv4,
    }))
    .expect("a node row")
}

/// The interface `firewall-peers`: the REAL producer in s3d (`leave_peers`, which its control loop
/// calls with the snapshot, and `read_status_in`, the reader of init's status) against the REAL
/// consumer in init (`NetExtras::settle`: the peers file read, `Firewall` applying it to a kernel
/// that records the batches, and the status written for s3d), in a directory of the test's own.
/// What a block's snapshot names is what the ruleset opens the cluster port to, address for
/// address: the other nodes at every IPv4 they are known by, not this node, no name; a change that
/// leaves the file as long as it was and is written within the same second is still read (the
/// stamp of a read file is more than its length and its second); a file init refuses leaves the
/// set it has and is read again once replaced; the largest set s3d writes is one init takes. The
/// other way: a firewall the kernel refused is `failed` in the status s3d reads, with init's own
/// time of failure for the `firewall` alert and an error event that names the reason; when it
/// applies, s3d reads `on` with the number of peers and the recovery event. Mutation checks,
/// written down for the RUN step: put the stamp of `netx::seen` back to length and whole second
/// (step 6 stays silent), spell the key `peer` in `peers_body` (init refuses the file whole: step
/// 1), let `peers_of` put names into the list (same), or leave `failed_since` out of init's
/// status (step 3: s3d dates the failure from its own clock).
#[test]
fn firewall_peers_pair() {
    use crate::init::firewall::{Firewall, Netfilter};
    use crate::init::netx::NetExtras;
    use crate::s3d::netops::{
        firewall_failed_since, leave_peers, read_status_in, status_events, Seen,
    };
    use azlin_proto::admin_doc::FirewallState;
    use azlin_proto::control::ControlSnapshot;
    use azlin_proto::node_toml::NodeToml;
    use azlin_proto::units::{Secs, UnixSecs};
    use std::net::Ipv4Addr;

    /// A kernel without nf_tables: every batch is refused.
    struct Refuses;
    impl Netfilter for Refuses {
        fn send(&mut self, _batch: &[u8], _acks: &[u32]) -> Result<(), String> {
            Err("nf_tables refused the batch".into())
        }
    }
    /// A kernel that takes every batch and keeps it.
    #[derive(Default)]
    struct Takes {
        batches: Vec<Vec<u8>>,
    }
    impl Netfilter for Takes {
        fn send(&mut self, batch: &[u8], _acks: &[u32]) -> Result<(), String> {
            self.batches.push(batch.to_vec());
            Ok(())
        }
    }
    let ip = |s: &str| s.parse::<Ipv4Addr>().expect("an address");
    // an address in a batch: its four bytes (the set's elements are the raw value)
    let holds = |batch: &[u8], addr: &str| {
        let octets = ip(addr).octets();
        batch.windows(4).any(|w| w == octets)
    };

    let dir = tempfile::tempdir().expect("a temp dir");
    let peers_file = dir.path().join("firewall").join("peers.json");
    std::fs::create_dir(peers_file.parent().expect("a directory")).expect("the peers directory");
    let status_file = dir.path().join("netx.json");
    let node = NodeToml::parse(&node_toml_text("[firewall]\nenabled = true\n"))
        .expect("a node.toml with the firewall on");
    // the block as s3d's snapshot has it, seen from node 1
    let mut snap = ControlSnapshot {
        nodes: vec![
            peer_node(1, Some("203.0.113.1"), "203.0.113.1:7000"),
            peer_node(2, Some("203.0.113.2"), "203.0.113.2:7000"),
            // dialed at its host's address, which the cluster port must be open to as well
            peer_node(3, None, "10.0.2.2:17003"),
            // dialed by name: its IPv4 is all there is to open by address
            peer_node(4, Some("203.0.113.4"), "n4.internal:7000"),
        ],
        ..Default::default()
    };
    snap.node_config
        .insert("vswitch_addr:3".into(), "10.42.0.13".into());
    let mut seen = Seen::default();

    // 1. s3d leaves the peers, init's firewall boots on a kernel that refuses it
    leave_peers(&peers_file, &snap, 1, &mut seen);
    let mut x = NetExtras::with(
        Firewall::boot_for(Some(&node), &mut Refuses, Secs::new(0), true),
        Default::default(),
        Some(&node),
        &status_file,
    );

    // 2. what s3d reads of it: failed, with the reason and init's own time of failure
    let failed = read_status_in(&status_file).expect("s3d reads init's status");
    assert_eq!(failed.firewall.state, FirewallState::Failed);
    assert_eq!(
        failed.firewall.error.as_deref(),
        Some("nf_tables refused the batch")
    );
    let events = status_events(None, &failed);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        (events[0].kind, events[0].level),
        ("firewall", log::Level::Error)
    );
    assert!(
        events[0].message.contains("nf_tables refused the batch"),
        "{}",
        events[0].message
    );
    let since = failed
        .firewall
        .failed_since
        .expect("init dates the failure");
    // 3. the alert's time is init's, not the time s3d first looked
    assert_eq!(
        firewall_failed_since(None, Some(&failed), UnixSecs::new(since + 900)),
        Some(since)
    );

    // 4. the kernel takes it now: the ruleset is applied with the peers s3d named
    let mut kernel = Takes::default();
    x.settle(&peers_file, &mut kernel, Secs::new(100));
    let want = ["10.0.2.2", "10.42.0.13", "203.0.113.2", "203.0.113.4"];
    assert_eq!(
        x.firewall.peers,
        want.iter().map(|a| ip(a)).collect::<Vec<_>>(),
        "every other node at every address it is known by, sorted, no name, not this node"
    );
    assert_eq!(kernel.batches.len(), 1, "the whole ruleset, once");
    for a in want {
        assert!(holds(&kernel.batches[0], a), "{a} is not in the ruleset");
    }
    assert!(
        !holds(&kernel.batches[0], "203.0.113.1"),
        "this node is not its own peer"
    );
    let on = read_status_in(&status_file).expect("s3d reads init's status");
    assert_eq!(on.firewall.state, FirewallState::On);
    assert_eq!(on.firewall.peers, 4);
    assert_eq!(on.firewall.failed_since, None);
    let events = status_events(Some(&failed), &on);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].level, log::Level::Warn);
    assert!(
        events[0].message.contains("is up now"),
        "{}",
        events[0].message
    );
    assert_eq!(
        firewall_failed_since(Some(since), Some(&on), UnixSecs::new(since + 60)),
        None,
        "the alert ends with the failure"
    );

    // 5. nothing changed: s3d writes nothing, init sends nothing
    leave_peers(&peers_file, &snap, 1, &mut seen);
    x.settle(&peers_file, &mut kernel, Secs::new(101));
    assert_eq!(kernel.batches.len(), 1);

    // 6. one node's address changes to one of the same length, within the same second: the file is
    //    as long as it was, and init reads it
    snap.nodes[3].ipv4 = Some("203.0.113.9".into());
    leave_peers(&peers_file, &snap, 1, &mut seen);
    x.settle(&peers_file, &mut kernel, Secs::new(102));
    assert_eq!(
        kernel.batches.len(),
        2,
        "the change of the same length was not read"
    );
    assert!(holds(&kernel.batches[1], "203.0.113.9"));
    assert!(
        !holds(&kernel.batches[1], "203.0.113.4"),
        "the old address stayed in the set"
    );
    assert_eq!(x.firewall.status().peers, 4);

    // 7. a file init refuses leaves the set as it is: nothing is sent
    std::fs::write(&peers_file, r#"{"peers": ["not an address"]}"#).expect("written by hand");
    x.settle(&peers_file, &mut kernel, Secs::new(103));
    assert_eq!(kernel.batches.len(), 2, "a refused file changed the set");
    assert_eq!(x.firewall.status().peers, 4);
    // and the next file s3d leaves is read (a refused stamp is not remembered as read)
    snap.nodes
        .push(peer_node(5, Some("203.0.113.5"), "203.0.113.5:7000"));
    leave_peers(&peers_file, &snap, 1, &mut seen);
    x.settle(&peers_file, &mut kernel, Secs::new(104));
    assert_eq!(kernel.batches.len(), 3);
    assert!(holds(&kernel.batches[2], "203.0.113.5"));
    assert_eq!(x.firewall.status().peers, 5);

    // 8. a snapshot that names no nodes yet changes nothing: the file stays what it was
    let before = std::fs::read(&peers_file).expect("reads");
    leave_peers(&peers_file, &ControlSnapshot::default(), 1, &mut seen);
    assert_eq!(std::fs::read(&peers_file).expect("reads"), before);

    // 9. the largest set s3d writes (the most peers there are) is one init takes whole
    let big = ControlSnapshot {
        nodes: std::iter::once(peer_node(1, Some("203.0.113.1"), "203.0.113.1:7000"))
            .chain((0..300).map(|i| {
                let addr = format!("198.51.{}.{}", 100 + i / 200, 1 + i % 200);
                peer_node(10 + i64::from(i), Some(&addr), &format!("{addr}:7000"))
            }))
            .collect(),
        ..Default::default()
    };
    leave_peers(&peers_file, &big, 1, &mut Seen::default());
    x.settle(&peers_file, &mut kernel, Secs::new(105));
    assert_eq!(
        x.firewall.peers.len(),
        crate::init::firewall::MAX_PEERS,
        "s3d writes at most the most there are, init takes them all"
    );
}

// ---- node-toml: init's copy of node.toml, and what each program gets of it ----------------------

/// The interface `node-toml`: the REAL producer in init (`install_node_toml_as`, which boot calls for
/// `/run/azlin/node.toml`; the answer to a change s3d asked for; `Supervisor::given_now`, what a child
/// gets on its standard input at each start) against the REAL consumer in the children
/// (`read_settings`, what `init::locks::begin` reads there). init's copy is its own read-only file
/// (0400), before and after a change; s3d gets the whole of it but the token of the log shipper, but the
/// control token when a program beside it asks the control database, and but the seed, instead of which it
/// has the two keys that are its own; the program beside it gets the token; the log
/// shipper gets its node id, its database and the roots, and never the seed; a node.toml that does not
/// parse starts no s3d, and the log shipper still gets its token out of it (that is when the logs
/// matter); and a control token s3d renewed is the one both get afterwards. Mutation checks, written
/// down for the RUN step: rename the key `control_token` in `NodeToml` (the log shipper finds no token),
/// install with mode 0640 (step 1), or leave `keep_for_init` out of the answer to a change (the
/// rewritten file is 0600 in step 4).
#[test]
fn node_toml_pair() {
    use crate::contract::started::{
        read_settings, LineName, LogDatabase, LogSettings, StoreSettings,
    };
    use crate::init::between_programs::{lines_of, Between};
    use crate::init::install_node_toml_as;
    use crate::init::supervisor::{Beside, Supervisor};
    use crate::s3d::admin::{answer_requests, ConfigRequest, Files};
    use crate::s3d::node_rows::RowsSettings;
    use azlin_proto::keys::HasStoreKeys;
    use azlin_proto::node_toml::{LogsToml, Net, NodeToml};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    // a node.toml with everything the log shipper is given, and some of what only s3d is
    let mut n = NodeToml::parse(&node_toml_text("")).expect("a minimal node.toml");
    n.node_id = 41;
    n.control_token = "eyJ.the.token".into();
    n.control_url = Some("https://control.example.net/".into());
    n.tls.control_roots =
        vec!["-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n".into()];
    n.admin_token_sha256 = Some("ab".repeat(32));
    n.dns = vec!["9.9.9.9".into()];
    n.net = vec![Net {
        iface: "eth0".into(),
        dhcp: true,
        ..Default::default()
    }];
    let text = n.to_toml();

    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("node.toml");
    let at = path.to_str().expect("a path");
    // the user and group of the test: chown to one's own is allowed to everyone
    let me = (
        rustix::process::getuid().as_raw(),
        rustix::process::getgid().as_raw(),
    );
    let is_inits_alone = || {
        let meta = std::fs::metadata(&path).expect("it is there");
        assert_eq!(meta.permissions().mode() & 0o777, 0o400);
        assert_eq!((meta.uid(), meta.gid()), me);
    };
    let disks = ["/data/azlin-data0".to_string()];
    let between = std::sync::Arc::<Between>::default();
    // this build may have no address of a control database; then nobody asks one, and the token stays where it was
    let with_rows = lines_of(&n).contains(&LineName::Rows);
    let of_s3d = |token: &str| if with_rows { "" } else { token }.to_string();
    let rows_gets = || -> RowsSettings {
        let rows = Supervisor::beside(Beside::Rows, at, &between);
        let (given, _) = rows.given_now().expect("the program has settings");
        read_settings(&given[..]).expect("it reads what init gives it")
    };
    let s3d_gets = || -> Result<StoreSettings, String> {
        let (given, _) = Supervisor::s3d(at, &disks, &between).given_now()?;
        Ok(read_settings(&given[..]).expect("s3d reads what init gives it"))
    };
    let logship_gets = || -> LogSettings {
        let (given, _) = Supervisor::logship(at)
            .given_now()
            .expect("the log shipper has settings");
        read_settings(&given[..]).expect("the log shipper reads what init gives it")
    };

    // 1. init installs it; it lies as init's own read-only file, and s3d gets the whole of it
    install_node_toml_as(at, &text, me).expect("init installs node.toml");
    is_inits_alone();
    assert_eq!(std::fs::read_to_string(&path).expect("reads"), text);
    let s3d = s3d_gets().expect("s3d is started");
    let mut its_own = n.clone();
    its_own.control_token = of_s3d("eyJ.the.token").into();
    assert_ne!(s3d.node.seed.0, n.seed.0, "the store has the seed");
    its_own.seed = s3d.node.seed.clone();
    let of_the_seed = n.seed.store_keys().sign_pubkey();
    assert_eq!(s3d.keys.sign_pubkey(), of_the_seed);
    assert_eq!(
        s3d.node.to_toml(),
        its_own.to_toml(),
        "s3d's settings are the file"
    );
    assert_eq!(rows_gets(), RowsSettings::of(&n));
    assert_eq!(
        s3d.data_dirs,
        [std::path::PathBuf::from("/data/azlin-data0")]
    );

    // 2. the log shipper gets its own part, with the same values
    assert_eq!(
        logship_gets(),
        LogSettings {
            node_id: 41,
            database: LogDatabase::Shared {
                control_url: Some("https://control.example.net/".into()),
                token: "eyJ.the.token".to_string().into(),
            },
            control_roots: n.tls.control_roots.clone(),
        }
    );
    let given = String::from_utf8(Supervisor::logship(at).given_now().expect("given").0);
    let given = given.expect("text");
    let seed = text
        .lines()
        .find_map(|l| l.strip_prefix("seed = "))
        .expect("a seed")
        .trim_matches('"');
    assert!(!given.contains(seed), "the log shipper has the seed");

    // 3. a node.toml that does not parse (init installs it all the same): s3d is not started, and the
    //    log shipper gets its token
    let broken = format!("{text}\n[net]\niface = 3\n");
    install_node_toml_as(at, &broken, me).expect("init installs a file it cannot parse");
    assert!(s3d_gets().is_err());
    let logs = logship_gets();
    assert_eq!(
        (logs.node_id, logs.database.token().expose().as_str()),
        (41, "eyJ.the.token")
    );

    // 4. the good file again, and a control token s3d renewed: init answers the request, and both get
    //    the new one out of a file that is still init's alone
    install_node_toml_as(at, &text, me).expect("init installs node.toml");
    let requests = dir.path().join("config");
    std::fs::create_dir(&requests).expect("the request directory");
    let renew = ConfigRequest {
        id: "r1".into(),
        control_token: Some("eyJ.renewed".into()),
        ..Default::default()
    };
    std::fs::write(
        requests.join("r1.json"),
        serde_json::to_vec(&renew).expect("a request"),
    )
    .expect("s3d leaves the request");
    assert_eq!(answer_requests(&requests, &Files::only(&path), None), 1);
    assert_eq!(
        std::fs::read_to_string(requests.join("r1.done")).expect("init answered"),
        "1 file(s)"
    );
    crate::init::keep_for_init(at, me).expect("the rewritten file is init's");
    is_inits_alone();
    let s3d = s3d_gets().expect("s3d is started");
    assert_eq!(*s3d.node.control_token.expose(), of_s3d("eyJ.renewed"));
    assert_eq!(rows_gets().token.expose(), "eyJ.renewed");
    let logs = logship_gets();
    assert_eq!(logs.database.token().expose(), "eyJ.renewed");
    assert_eq!(logs.node_id, 41, "the rest of the file stays");

    // 5. a node.toml with a token for the log: each program gets its own and not the other's
    n.logs = Some(LogsToml {
        address: "libsql://logs.example.net".into(),
        token: "eyJ.for.the.log".to_string().into(),
    });
    install_node_toml_as(at, &n.to_toml(), me).expect("init installs node.toml");
    assert_eq!(s3d_gets().expect("s3d is started").node.logs, None);
    assert_eq!(
        logship_gets().database,
        LogDatabase::Own {
            address: "libsql://logs.example.net".into(),
            token: "eyJ.for.the.log".to_string().into(),
        }
    );
}

// ---- log-ring: the lines init keeps, the lines logship ships ------------------------------------

/// The interface `log-ring`: the REAL producer in init (`Store`, which the ring's writer thread
/// appends to and writes `boot.json` through, the move of the tmpfs ring onto a data disk, and
/// `status::json`, the boot status it keeps beside the segments) against the REAL consumer in
/// logship (`ring_roots_in` and `boots_in`, `current_boot_in`, `records_after`, `boot_status`, and
/// `mark_shipped_in`, the marker the ring's writer reads back), in directories of the test's own.
/// What init writes is what logship ships: every line once and in order, whatever the line holds
/// (the ring is NDJSON), across the tmpfs ring and the ring on a disk and across the move between
/// them; the boots are the ones on the rings, the running one named by tmpfs; `boot.json` is
/// read as the status init wrote; and what logship says it shipped is what the writer does not count
/// as lost when it pushes lines out of a full ring (the same ring, written the same way, loses
/// the lines of its oldest segment without the marker and none with it). Mutation checks, written
/// down for the RUN step: name the segments by anything but their first line (the lines come out
/// in another order or twice), spell the marker `<seq> <boot>` in one half (the lost count of the
/// shipped ring is not 0), or give `boot.json` another key than `boot_id` (the status is not read).
#[test]
fn log_ring_pair() {
    use crate::init::logship::{
        boot_status, boots_in, current_boot_in, mark_shipped_in, records_after, ring_roots_in,
    };
    use crate::init::ring::{self, Level, Record, Source, Store};

    let rec = |seq: u64, level: Level, text: &str| Record {
        seq,
        at_ms: 1_790_000_000_000 + seq as i64 * 1000,
        boot_us: seq * 10,
        source: Source::S3d,
        level,
        message: text.to_string(),
    };
    let root = tempfile::tempdir().expect("a temp dir");
    let tmp_root = root.path().join("run").join("log");
    // where init binds the ring of the data disk azlin-data0 for the log shipper
    let disks = root.path().join("ring");
    let disk_root = disks.join("azlin-data0");

    // 1. an earlier boot on the disk, and this one on tmpfs, with a line no plain text holds
    let mut old = Store::open(&disk_root, "boot-old", 1 << 20).expect("the disk ring opens");
    old.append(&[rec(1, Level::Info, "an earlier line")], None)
        .expect("appended");
    let mut now = Store::open(&tmp_root, "boot-new", 1 << 20).expect("the tmpfs ring opens");
    let odd = "a \"quoted\" line\nwith a newline, a tab\t and a snowman \u{2603}";
    let mut lines = vec![
        rec(1, Level::Info, "init: up"),
        rec(2, Level::Warn, odd),
        rec(3, Level::Error, "s3d exited 70"),
        rec(4, Level::Debug, ""),
    ];
    now.append(&lines, None).expect("appended");
    crate::init::status::init("boot-new", Some("a".into()));
    now.write_status(&crate::init::status::json(4, 0).expect("a status"))
        .expect("boot.json is written");

    // 2. what logship finds: both boots, the running one by tmpfs, its lines whole and in order
    let roots = ring_roots_in(&tmp_root, &disks);
    assert_eq!(roots, [tmp_root.clone(), disk_root.clone()]);
    assert_eq!(current_boot_in(&tmp_root).as_deref(), Some("boot-new"));
    let (map, order) = boots_in(&roots);
    assert_eq!(map.len(), 2, "{map:?}");
    assert!(order.iter().any(|b| b == "boot-old") && order.iter().any(|b| b == "boot-new"));
    let new_dirs = &map["boot-new"];
    assert_eq!(new_dirs, &[now.dir().to_path_buf()]);
    assert_eq!(records_after(new_dirs, 0, 1000), lines, "every line, whole");
    assert_eq!(
        records_after(new_dirs, 2, 1000),
        lines[2..],
        "after the cursor"
    );
    assert_eq!(
        records_after(new_dirs, 0, 3),
        lines[..3],
        "at most the limit"
    );
    assert_eq!(
        records_after(&map["boot-old"], 0, 1000),
        [rec(1, Level::Info, "an earlier line")]
    );
    let (_, status) = boot_status(new_dirs).expect("logship reads boot.json");
    assert_eq!(status.boot_id, "boot-new");
    assert_eq!(status.slot.as_deref(), Some("a"));
    assert_eq!(status.release, azlin_proto::version());
    assert_eq!((status.lines, status.dropped), (4, 0));

    // 3. a data disk comes: the tmpfs ring moves onto it and the writer goes on there; the lines
    //    are still each once and in order, and the status moved with them
    let mut disk = Store::open(&disk_root, "boot-new", 1 << 20).expect("the boot on the disk");
    assert_eq!(disk.import(now.dir()).expect("the move"), 1);
    let more = [
        rec(5, Level::Info, "after the move"),
        rec(6, Level::Warn, "again"),
    ];
    disk.append(&more, None).expect("appended");
    lines.extend(more);
    let (map, _) = boots_in(&roots);
    assert_eq!(
        map["boot-new"].len(),
        2,
        "one directory on each ring: {map:?}"
    );
    assert_eq!(records_after(&map["boot-new"], 0, 1000), lines);
    assert_eq!(records_after(&map["boot-new"], 4, 1000), lines[4..]);
    let (_, status) = boot_status(&map["boot-new"]).expect("boot.json moved with the ring");
    assert_eq!(status.boot_id, "boot-new");

    // 4. a full ring and the marker: the same lines pushed through a ring that holds two segments,
    //    with and without what logship says it shipped
    let lost = |marked: bool| -> u64 {
        let dir = tempfile::tempdir().expect("a temp dir");
        let marker = dir.path().join("shipped");
        let mut store = Store::open(&dir.path().join("log"), "boot-full", 2 << 20).expect("opens");
        if marked {
            // logship has the first 400 lines (more than the first segment holds)
            mark_shipped_in(&marker, "boot-full", 400).expect("logship writes the marker");
            assert_eq!(ring::shipped_in(&marker, "boot-full"), Some(400));
            assert_eq!(ring::shipped_in(&marker, "another-boot"), None);
        }
        let text = "x".repeat(4000);
        let mut pushed_out = 0;
        for batch in 0..7u64 {
            let recs: Vec<Record> = (1..=100)
                .map(|i| rec(batch * 100 + i, Level::Info, &text))
                .collect();
            // what the writer thread does: the marker as logship left it, then the append
            let shipped = ring::shipped_in(&marker, "boot-full");
            pushed_out += store.append(&recs, shipped).expect("appended");
        }
        pushed_out
    };
    assert!(
        lost(false) > 0,
        "a ring that pushed lines out unshipped counts them"
    );
    assert_eq!(
        lost(true),
        0,
        "what logship says it shipped is not lost when the ring pushes it out"
    );
}

// ---- dhcp: the lease the network's server gives -------------------------------------------------

/// The options of a DHCP message as a server reads them (RFC 2131 §2: 0 pads, 255 ends, every other
/// option has a length byte). A message that does not end its options, cuts one, or names one twice
/// is not a message.
fn dhcp_options(p: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, String> {
    let mut out: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut i = 240;
    loop {
        match p.get(i).copied() {
            None => return Err("the options do not end with 255".into()),
            Some(0) => i += 1,
            Some(255) => return Ok(out),
            Some(code) => {
                let len = usize::from(p.get(i + 1).copied().ok_or("an option without a length")?);
                let value = p.get(i + 2..i + 2 + len).ok_or("an option cut short")?;
                if out.iter().any(|(c, _)| *c == code) {
                    return Err(format!("option {code} twice"));
                }
                out.push((code, value.to_vec()));
                i += 2 + len;
            }
        }
    }
}

/// The step of the exchange a client's message belongs to, as RFC 2131 §4.3.1 (DISCOVER), §4.3.2
/// (REQUEST in SELECTING, Table 5) and §4.4.5 (RENEWING, REBINDING) tell it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DhcpStep {
    Discover,
    Selecting {
        offered: [u8; 4],
        server: [u8; 4],
        xid: [u8; 4],
    },
    Renew {
        held: [u8; 4],
    },
}

/// What RFC 2131 says a client's `p` holds at `step`: a BOOTREQUEST of ethernet, the client's own
/// hardware address, nothing in the server's fields, the cookie, the message type, the broadcast
/// bit set when the client has no address to be answered at (and clear when it has), the requested
/// address (50) and the server's identifier (54) exactly where Table 5 puts them, and the options
/// whose values this node applies in its parameter request list (55).
fn dhcp_client_violations(p: &[u8], mac: [u8; 6], step: DhcpStep) -> Vec<String> {
    let mut bad = Vec::new();
    let field = |from: usize, to: usize| p.get(from..to).unwrap_or(&[]);
    if p.len() < 240 {
        return vec![format!("{} bytes, fewer than the fixed fields", p.len())];
    }
    for (what, ok) in [
        ("op is not BOOTREQUEST", p[0] == 1),
        ("htype is not ethernet", p[1] == 1),
        ("hlen is not 6", p[2] == 6),
        ("hops is not 0", p[3] == 0),
        ("yiaddr is set", field(16, 20) == [0; 4]),
        ("siaddr is set", field(20, 24) == [0; 4]),
        ("giaddr is set", field(24, 28) == [0; 4]),
        (
            "chaddr is not the client's hardware address",
            field(28, 34) == mac,
        ),
        ("chaddr is not padded with zeros", field(34, 44) == [0; 10]),
        ("sname or file is set", field(44, 236) == [0; 192]),
        ("no magic cookie", field(236, 240) == [99, 130, 83, 99]),
    ] {
        if !ok {
            bad.push(what.to_string());
        }
    }
    let broadcast = p[10] & 0x80 != 0;
    let ciaddr: [u8; 4] = field(12, 16).try_into().unwrap_or([9; 4]);
    let opts = match dhcp_options(p) {
        Ok(o) => o,
        Err(e) => {
            bad.push(e);
            return bad;
        }
    };
    let opt = |code: u8| {
        opts.iter()
            .find(|(c, _)| *c == code)
            .map(|(_, v)| v.as_slice())
    };
    let (kind, want_ciaddr, want_broadcast, requested, server) = match step {
        DhcpStep::Discover => (1u8, [0; 4], true, None, None),
        DhcpStep::Selecting {
            offered, server, ..
        } => (3u8, [0; 4], true, Some(offered), Some(server)),
        DhcpStep::Renew { held } => (3u8, held, false, None, None),
    };
    if opt(53) != Some(&[kind][..]) {
        bad.push(format!("option 53 is {:?}, not {kind}", opt(53)));
    }
    if ciaddr != want_ciaddr {
        bad.push(format!("ciaddr is {ciaddr:?}, not {want_ciaddr:?}"));
    }
    if broadcast != want_broadcast {
        bad.push(format!(
            "the broadcast bit is {broadcast}, not {want_broadcast}"
        ));
    }
    if opt(50) != requested.as_ref().map(|r| &r[..]) {
        bad.push(format!(
            "requested address (50) is {:?}, not {requested:?}",
            opt(50)
        ));
    }
    if opt(54) != server.as_ref().map(|s| &s[..]) {
        bad.push(format!(
            "server identifier (54) is {:?}, not {server:?}",
            opt(54)
        ));
    }
    if let DhcpStep::Selecting { xid, .. } = step {
        if field(4, 8) != xid {
            bad.push("xid is not the offer's".to_string());
        }
    }
    let wanted = opt(55).unwrap_or(&[]);
    for code in [1u8, 3, 6, 51] {
        if !wanted.contains(&code) {
            bad.push(format!("parameter {code} is not requested (55)"));
        }
    }
    bad
}

/// How a server lays its options out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DhcpLayout {
    /// The message type first, the options in the order of the RFC's examples, one 255.
    Plain,
    /// What real servers send: padding first, relay-agent information, a domain name and an NTP
    /// server nobody asked for, two routers, the message type last, an infinite lease, and bytes
    /// after the 255.
    Quirky,
}

/// A DHCP server for one client, as the network gives one (the test stands it in: the node's
/// provider's is not ours). It answers what RFC 2131 §4.3 tells a server to answer, and records
/// what the client's messages got wrong ([`dhcp_client_violations`]).
#[derive(Debug, Clone)]
struct Dhcpd {
    id: [u8; 4],
    yiaddr: [u8; 4],
    mask: [u8; 4],
    routers: Vec<[u8; 4]>,
    dns: Vec<[u8; 4]>,
    lease: u32,
    layout: DhcpLayout,
    /// The first REQUEST of the exchange is refused (DHCPNAK).
    nak_first_request: bool,
    /// Every renewal and rebinding is refused.
    nak_renewals: bool,
    /// Each answer is preceded by one for another client's transaction.
    other_client_first: bool,
}

impl Dhcpd {
    fn new() -> Dhcpd {
        Dhcpd {
            id: [127, 0, 0, 1],
            yiaddr: [192, 0, 2, 15],
            mask: [255, 255, 255, 0],
            routers: vec![[192, 0, 2, 1]],
            dns: vec![[192, 0, 2, 53], [9, 9, 9, 9]],
            lease: 3600,
            layout: DhcpLayout::Plain,
            nak_first_request: false,
            nak_renewals: false,
            other_client_first: false,
        }
    }

    /// The BOOTREPLY of type `kind` to `req`.
    fn reply(&self, req: &[u8], kind: u8, yiaddr: [u8; 4], ciaddr: [u8; 4], lease: u32) -> Vec<u8> {
        let nak = kind == 6;
        // a refusal names no address (RFC 2131 Table 3)
        let yiaddr = if nak { [0; 4] } else { yiaddr };
        let mut p = vec![0u8; 236];
        p[0] = 2;
        p[1] = 1;
        p[2] = 6;
        p[4..8].copy_from_slice(&req[4..8]);
        p[10..12].copy_from_slice(&req[10..12]);
        p[12..16].copy_from_slice(&ciaddr);
        p[16..20].copy_from_slice(&yiaddr);
        p[20..24].copy_from_slice(&self.id);
        p[28..44].copy_from_slice(&req[28..44]);
        p.extend_from_slice(&[99, 130, 83, 99]);
        let list = |code: u8, addrs: &[[u8; 4]]| -> Vec<u8> {
            let mut v = vec![code, 4 * addrs.len() as u8];
            addrs.iter().for_each(|a| v.extend_from_slice(a));
            v
        };
        let mut o: Vec<u8> = Vec::new();
        match self.layout {
            DhcpLayout::Plain => {
                o.extend([53, 1, kind]);
                o.extend([54, 4]);
                o.extend(self.id);
                if !nak {
                    o.extend([51, 4]);
                    o.extend(lease.to_be_bytes());
                    o.extend(list(1, &[self.mask]));
                    o.extend(list(3, &self.routers));
                    o.extend(list(6, &self.dns));
                }
                o.push(255);
            }
            DhcpLayout::Quirky => {
                o.extend([0, 0]);
                o.extend([82, 5, 1, 3, b'a', b'b', b'c']);
                if !nak {
                    o.extend([15, 11]);
                    o.extend(b"example.net");
                    o.extend([42, 4, 192, 0, 2, 123]);
                    o.extend(list(3, &self.routers));
                    o.extend(list(6, &self.dns));
                    o.extend(list(1, &[self.mask]));
                    o.extend([51, 4, 255, 255, 255, 255]);
                }
                o.extend([54, 4]);
                o.extend(self.id);
                o.extend([53, 1, kind]);
                o.push(255);
                o.extend([0; 30]);
                o.extend([7, 7, 7]);
            }
        }
        p.extend(o);
        p
    }

    /// Serves one client at `mac` on `sock` until `stop`; what the client got wrong, and the message
    /// types it sent in order.
    fn serve(
        self,
        sock: std::net::UdpSocket,
        mac: [u8; 6],
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> (Vec<String>, Vec<u8>) {
        use std::sync::atomic::Ordering;
        let mut bad = Vec::new();
        let mut types = Vec::new();
        let (mut offered, mut bound): (Option<([u8; 4], [u8; 4])>, Option<[u8; 4]>) = (None, None);
        let mut requests = 0u32;
        let mut buf = [0u8; 1500];
        sock.set_read_timeout(Some(Duration::from_millis(20)))
            .expect("a read timeout");
        while !stop.load(Ordering::Relaxed) {
            let Ok((n, from)) = sock.recv_from(&mut buf) else {
                continue;
            };
            let req = &buf[..n];
            let opts = match dhcp_options(req) {
                Ok(o) => o,
                Err(e) => {
                    bad.push(e);
                    continue;
                }
            };
            let Some(kind) = opts
                .iter()
                .find(|(c, _)| *c == 53)
                .and_then(|(_, v)| v.first().copied())
            else {
                bad.push("a message without a type".to_string());
                continue;
            };
            let xid: [u8; 4] = req
                .get(4..8)
                .and_then(|x| x.try_into().ok())
                .unwrap_or([0; 4]);
            let ciaddr: [u8; 4] = req
                .get(12..16)
                .and_then(|x| x.try_into().ok())
                .unwrap_or([0; 4]);
            types.push(kind);
            let (answer, step_bad) = match (kind, ciaddr == [0; 4]) {
                (1, _) => {
                    offered = Some((xid, self.yiaddr));
                    (
                        self.reply(req, 2, self.yiaddr, [0; 4], self.lease),
                        dhcp_client_violations(req, mac, DhcpStep::Discover),
                    )
                }
                (3, true) => {
                    requests += 1;
                    let (offer_xid, yiaddr) = offered.unwrap_or(([0; 4], [0; 4]));
                    let step = DhcpStep::Selecting {
                        offered: yiaddr,
                        server: self.id,
                        xid: offer_xid,
                    };
                    let nak = self.nak_first_request && requests == 1;
                    if !nak {
                        bound = Some(yiaddr);
                    }
                    let (kind, ya) = if nak { (6, [0; 4]) } else { (5, yiaddr) };
                    (
                        self.reply(req, kind, ya, [0; 4], self.lease),
                        dhcp_client_violations(req, mac, step),
                    )
                }
                (3, false) => {
                    let step = DhcpStep::Renew {
                        held: bound.unwrap_or([0; 4]),
                    };
                    let kind = if self.nak_renewals { 6 } else { 5 };
                    (
                        self.reply(req, kind, bound.unwrap_or([0; 4]), ciaddr, self.lease * 2),
                        dhcp_client_violations(req, mac, step),
                    )
                }
                (other, _) => {
                    bad.push(format!("message type {other} from a client"));
                    continue;
                }
            };
            bad.extend(step_bad);
            if self.other_client_first {
                let mut other = answer.clone();
                other[4] ^= 0xff;
                let _ = sock.send_to(&other, from);
            }
            let _ = sock.send_to(&answer, from);
        }
        (bad, types)
    }
}

/// The interface `dhcp`: the REAL client in init (`net::exchange` and `net::renew_exchange`, which
/// `dhcp()` and the renewal thread call, over the real link `Udp` on UDP sockets of the loopback
/// interface instead of port 68 of an interface) against a server the test writes from RFC 2131
/// alone, byte by byte, without the parser or the builder of `parse.rs`: it holds every message the
/// client sends to what the RFC says of it ([`dhcp_client_violations`]: the fields, the broadcast bit,
/// the requested address and the server identifier where Table 5 puts them, the transaction id of
/// the offer) and answers as servers do. The lease the node applies is the server's, field for field,
/// whether the server lays its options out plainly or as real ones do (padding, options nobody asked
/// for, the message type last, bytes after the end, an infinite lease); another client's answers are
/// not taken; a NAK sends the node back to DISCOVER and it still gets its lease; an offer of an
/// address no host can have is no lease; and a renewal and a rebinding are the messages of §4.4.5
/// and end in the new lease or in the NAK. Mutation checks, written down for the RUN step: drop the
/// broadcast flag from `dhcp_packet` (every DISCOVER is reported), send option 54 in a renewal
/// (reported), or stop the xid comparison in `dhcp_reply` (the other client's answer is taken).
#[test]
fn dhcp_pair() {
    use crate::init::net::{exchange, renew_exchange, Renewed, Udp};
    use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    let mac = [2, 0, 0, 0, 0, 7];
    let loopback = |port: u16| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    // a server of `cfg` and a client link to it
    let start = |cfg: Dhcpd| {
        let server = UdpSocket::bind(loopback(0)).expect("the server's socket");
        let at = match server.local_addr().expect("an address") {
            std::net::SocketAddr::V4(a) => a,
            other => panic!("an IPv6 address {other}"),
        };
        let client = UdpSocket::bind(loopback(0)).expect("the client's socket");
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || cfg.serve(server, mac, flag));
        (Udp::toward(client, at), stop, thread)
    };
    let finish = |stop: Arc<AtomicBool>,
                  thread: std::thread::JoinHandle<(Vec<String>, Vec<u8>)>| {
        stop.store(true, Ordering::Relaxed);
        thread.join().expect("the server ends")
    };
    let ip = |a: [u8; 4]| Ipv4Addr::from(a);
    let in_secs = |s: u64| Instant::now() + Duration::from_secs(s);

    // 1. a plain server: DISCOVER, OFFER, REQUEST, ACK, and the lease is the server's
    let cfg = Dhcpd::new();
    let (mut link, stop, thread) = start(cfg.clone());
    let lease = exchange(&mut link, mac, 0x1000, in_secs(10)).expect("a lease");
    assert_eq!(lease.addr, ip(cfg.yiaddr));
    assert_eq!(lease.mask, ip(cfg.mask));
    assert_eq!(lease.router, Some(ip(cfg.routers[0])));
    assert_eq!(lease.dns, [ip(cfg.dns[0]), ip(cfg.dns[1])]);
    assert_eq!(lease.server, Some(ip(cfg.id)));
    assert_eq!(lease.lease.get(), 3600);
    let (bad, types) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new(), "the client broke the RFC");
    assert_eq!(types, [1, 3], "DISCOVER, then REQUEST");

    // 2. the renewal of §4.4.5 to the lease's server, and the rebinding by broadcast: the new lease
    let (mut link, stop, thread) = start(cfg.clone());
    let held = exchange(&mut link, mac, 0x2000, in_secs(10)).expect("a lease");
    for to in [held.server, None] {
        match renew_exchange(&mut link, mac, &held, to, 0x3000, in_secs(10)) {
            Ok(Renewed::Ack(new)) => {
                assert_eq!(new.addr, held.addr);
                assert_eq!(
                    new.lease.get(),
                    7200,
                    "the new lease, not the old one ({to:?})"
                );
            }
            other => panic!("renewing ({to:?}): {other:?}"),
        }
    }
    let (bad, types) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new(), "the client broke the RFC");
    assert_eq!(types, [1, 3, 3, 3]);

    // 3. a server that takes the lease back: a NAK to a renewal
    let (mut link, stop, thread) = start(Dhcpd {
        nak_renewals: true,
        ..cfg.clone()
    });
    let held = exchange(&mut link, mac, 0x4000, in_secs(10)).expect("a lease");
    assert_eq!(
        renew_exchange(&mut link, mac, &held, held.server, 0x5000, in_secs(10)).ok(),
        Some(Renewed::Nak)
    );
    let (bad, _) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new());

    // 4. the options as real servers lay them out
    let quirky = Dhcpd {
        layout: DhcpLayout::Quirky,
        mask: [255, 255, 0, 0],
        routers: vec![[192, 0, 2, 1], [192, 0, 2, 2]],
        ..cfg.clone()
    };
    let (mut link, stop, thread) = start(quirky);
    let lease = exchange(&mut link, mac, 0x6000, in_secs(10)).expect("a lease");
    assert_eq!(lease.addr, ip(cfg.yiaddr));
    assert_eq!(lease.mask, ip([255, 255, 0, 0]));
    assert_eq!(lease.router, Some(ip([192, 0, 2, 1])), "the first router");
    assert_eq!(lease.dns, [ip(cfg.dns[0]), ip(cfg.dns[1])]);
    assert_eq!(lease.lease.get(), 0xFFFF_FFFF, "an infinite lease");
    let (bad, _) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new());

    // 5. another client's answers come first, every time: they are not taken
    let (mut link, stop, thread) = start(Dhcpd {
        other_client_first: true,
        yiaddr: [192, 0, 2, 99],
        ..cfg.clone()
    });
    let lease = exchange(&mut link, mac, 0x7000, in_secs(10)).expect("a lease");
    assert_eq!(lease.addr, ip([192, 0, 2, 99]));
    let (bad, types) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new());
    assert_eq!(types, [1, 3]);

    // 6. a NAK to the first REQUEST: the node asks again from DISCOVER and gets its lease
    let (mut link, stop, thread) = start(Dhcpd {
        nak_first_request: true,
        ..cfg.clone()
    });
    let lease = exchange(&mut link, mac, 0x8000, in_secs(20)).expect("a lease after the NAK");
    assert_eq!(lease.addr, ip(cfg.yiaddr));
    let (bad, types) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new());
    assert_eq!(
        types,
        [1, 3, 1, 3],
        "DISCOVER, REQUEST (NAK), DISCOVER, REQUEST"
    );

    // 7. an offer of an address no host can have is no lease: the exchange ends at its deadline
    let (mut link, stop, thread) = start(Dhcpd {
        yiaddr: [0, 0, 0, 0],
        ..cfg
    });
    let err = exchange(&mut link, mac, 0x9000, in_secs(2)).expect_err("no lease");
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    let (bad, types) = finish(stop, thread);
    assert_eq!(bad, Vec::<String>::new());
    assert!(
        types.iter().all(|t| *t == 1),
        "never a REQUEST for it: {types:?}"
    );
}

// ---- mkfs: the file system init asks the image's mkfs.xfs for -----------------------------------

/// The static `mkfs.xfs` of the image for this machine's architecture: `$AZLIN_MKFS_XFS`, else the
/// one `image/mkxfs.sh` built into `iso/out` (`azctl build --image-binaries`).
fn static_mkfs() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("AZLIN_MKFS_XFS") {
        return Some(p.into());
    }
    let p = azlin_proto::pins::gate::repo()
        .join("iso/out")
        .join(format!("mkfs.xfs-{}", std::env::consts::ARCH));
    p.is_file().then_some(p)
}

/// The interface `mkfs`: init's `System` host (`Host::mkfs`: the program, the arguments of
/// `mkfs_args_in`, the child the main loop's reaper takes) against the image's REAL static
/// `mkfs.xfs` (the one `image/mkxfs.sh` builds, run here on a file in place of a disk), and init's
/// own readers of what it wrote. The file that read blank (`disk_program::read::start_of`, the check a
/// format request is judged by) comes out as an XFS whose label init reads (`parse::xfs_label`, what the
/// census does with a first sector) back whole - `azlin-data3`, and `azlin-data12`, the longest
/// label a data disk has, which is the 12 bytes `sb_fname` holds - a label that is a data label
/// (`DataLabel`); the disk is no longer blank; and a second format of it is refused by mkfs.xfs
/// itself, exit not 0 and the label as it was, because init passes no `-f` (B7-TS2: with libblkid
/// linked the tool refuses a disk that carries a signature). It needs the image's mkfs.xfs; without it
/// the test says so and passes (`AZLIN_REQUIRE_MKFS=1` makes that a failure; the RUN step sets it
/// where `iso/out/mkfs.xfs-<arch>` exists). Mutation checks, written down for the RUN step: add
/// `-f` to `mkfs_args_in` (step 4 formats the second time), pass the label after `-L` as the
/// device (mkfs fails in step 2), or use `-m crc=0` (the superblock is v4: `xfs_label` still reads
/// it, but the image's kernel and xfsprogs expect v5 - the test reads the version byte).
#[test]
fn mkfs_pair() {
    use crate::init::disk_program::{read::start_of, Holds, Start};
    use crate::init::format::{Host, System};
    use crate::init::parse;
    use azlin_proto::node_toml::labels::DataLabel;
    use std::io::Read;

    let Some(mkfs) = static_mkfs() else {
        crate::util::skipped(
            "mkfs_pair",
            "AZLIN_REQUIRE_MKFS",
            &format!(
                "no iso/out/mkfs.xfs-{} (azctl build --image-binaries) and no AZLIN_MKFS_XFS",
                std::env::consts::ARCH
            ),
        );
        return;
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let host = System::at(mkfs, dir.path().to_path_buf());
    let blank_disk = |name: &str| {
        let path = dir.path().join(name);
        std::fs::File::create(&path)
            .and_then(|f| f.set_len(512 << 20))
            .expect("a sparse disk");
        path
    };
    // the child is ours: wait for it here, as the main loop's reaper does
    let format = |disk: &str, label: &str| -> Option<i32> {
        let pid = host.mkfs(disk, label).expect("mkfs starts");
        rustix::process::waitpid(
            rustix::process::Pid::from_raw(pid),
            rustix::process::WaitOptions::empty(),
        )
        .expect("waitpid")
        .expect("the child ended")
        .1
        .exit_status()
    };
    let first_sector = |path: &std::path::Path| -> [u8; 512] {
        let mut sector = [0u8; 512];
        std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut sector))
            .expect("the first sector reads");
        sector
    };

    let holds = |path: &std::path::Path| -> Holds {
        let mut disk = std::fs::File::open(path).expect("the disk opens");
        match start_of(&mut disk) {
            Start::Read { holds, .. } => holds,
            Start::Unreadable => panic!("{} does not read", path.display()),
        }
    };

    // 1. a disk that reads blank is formatted, and init reads its label back
    let disk = blank_disk("sdz");
    assert_eq!(holds(&disk), Holds::Nothing);
    assert_eq!(format("sdz", "azlin-data3"), Some(0), "mkfs.xfs failed");
    let sector = first_sector(&disk);
    assert_eq!(parse::xfs_label(&sector).as_deref(), Some("azlin-data3"));
    assert!(DataLabel::parse("azlin-data3").is_some());
    assert_eq!(
        u32::from_be_bytes([sector[4], sector[5], sector[6], sector[7]]),
        4096,
        "sb_blocksize: a file system of 4 KiB blocks"
    );
    assert_eq!(
        u16::from_be_bytes([sector[100], sector[101]]) & 0xf,
        5,
        "sb_versionnum is 5: checksummed metadata (crc=1)"
    );
    assert_eq!(
        holds(&disk),
        Holds::Something,
        "a formatted disk is not offered as blank again"
    );

    // 2. the longest label a data disk has fits the 12 bytes of the superblock
    let other = blank_disk("sdy");
    assert_eq!(format("sdy", "azlin-data12"), Some(0));
    assert_eq!(
        parse::xfs_label(&first_sector(&other)).as_deref(),
        Some("azlin-data12")
    );

    // 3. init passes no -f: mkfs.xfs itself refuses the disk that carries a file system, and the
    //    label is as it was
    assert_ne!(
        format("sdz", "azlin-data4"),
        Some(0),
        "mkfs.xfs formatted a disk that carries a file system"
    );
    assert_eq!(
        parse::xfs_label(&first_sector(&disk)).as_deref(),
        Some("azlin-data3")
    );
}

// ---- children: the processes init starts and the lines they print --------------------------------

/// The interface `children`: the REAL producer in init (`Supervisor::given_now`: what it writes to the
/// standard input of s3d and logship, `set_data_dirs` for the disks mounted since boot) against the REAL
/// consumer in the children (`read_settings`) and, the other way, the lines the children print (the
/// logger's `format_line`, logship's `say_line`, the `error_line` a role that ended in an error says)
/// against init's reading of them (`parse::s3d_level`, the level a child's line gets in the ring). s3d
/// gets the data directories the supervisor was given, in their order, and again after the disks mounted
/// since boot were told to it; each program refuses the settings of the other; and every level a child
/// prints is the level init files the line under, whatever the line says (a message with the word ERROR
/// in it is not an error). The way over a real process is tested in `tests/locks.rs`. Mutation checks,
/// written down for the RUN step: rename `data_dirs` in what init writes (s3d refuses the settings), or
/// put the level after the text in `format_line` (every line is info).
#[test]
fn children_pair() {
    use crate::contract::exit::error_line;
    use crate::contract::started::{read_settings, LogSettings, StoreSettings};
    use crate::init::logship::say_line;
    use crate::init::parse::s3d_level;
    use crate::init::supervisor::Supervisor;
    use crate::util::logging::format_line;
    use azlin_proto::units::UnixSecs;
    use log::Level;
    use std::path::PathBuf;

    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("node.toml");
    std::fs::write(&file, node_toml_text("log_level = \"debug\"\n")).expect("a node.toml");
    let node_toml = file.to_str().expect("a path");
    let given = |to: &Supervisor| to.given_now().expect("node.toml reads").0;

    // 1. s3d: node.toml and the data disks that are mounted when it starts
    let dirs: Vec<String> = ["/data/azlin-data0", "/data/azlin-data12"]
        .map(String::from)
        .to_vec();
    let mut s3d = Supervisor::s3d(node_toml, &dirs, &Default::default());
    let disks_of = |s3d: &Supervisor| -> Vec<PathBuf> {
        let settings: StoreSettings = read_settings(&given(s3d)[..]).expect("s3d reads them");
        assert_eq!(settings.node.node_id, 7);
        settings.data_dirs
    };
    let paths = |of: &[String]| of.iter().map(PathBuf::from).collect::<Vec<_>>();
    assert_eq!(disks_of(&s3d), paths(&dirs));
    // a disk mounted since boot reaches the next start, in its place
    let more = vec![
        dirs[0].clone(),
        "/data/azlin-data3".to_string(),
        dirs[1].clone(),
    ];
    s3d.set_data_dirs(&more);
    assert_eq!(disks_of(&s3d), paths(&more));
    // a node with no data disk yet
    assert!(disks_of(&Supervisor::s3d(node_toml, &[], &Default::default())).is_empty());

    // 2. each program refuses the settings of the other: a start in the wrong role reads no secret
    let logship = Supervisor::logship(node_toml);
    read_settings::<LogSettings>(&given(&logship)[..]).expect("the log shipper reads them");
    assert!(read_settings::<LogSettings>(&given(&s3d)[..]).is_err());
    assert!(read_settings::<StoreSettings>(&given(&logship)[..]).is_err());

    // 3. the level of the log comes with the settings: the environment is empty
    let settings: StoreSettings = read_settings(&given(&s3d)[..]).expect("s3d reads them");
    assert_eq!(
        settings.node.log_level,
        azlin_proto::node_toml::LogLevel::Debug
    );

    // 4. the lines they print: the level init files each under is the level it was printed at
    for (printed, filed) in [
        (Level::Error, "error"),
        (Level::Warn, "warn"),
        (Level::Info, "info"),
        (Level::Debug, "debug"),
        (Level::Trace, "debug"),
    ] {
        let line = format_line(
            UnixSecs::new(1_790_000_000),
            printed,
            "[n7] ",
            &format_args!("a message with ERROR, WARN and panicked in it ({printed})"),
        );
        assert!(line.ends_with('\n'), "one line");
        assert_eq!(s3d_level(line.trim_end()), filed, "{line}");
    }
    for (word, filed) in [("ERROR", "error"), ("WARN", "warn"), ("INFO", "info")] {
        let line = say_line(UnixSecs::new(1_790_000_000), word, "shipping the log ring");
        assert_eq!(s3d_level(&line), filed, "{line}");
    }
    let line = error_line(&anyhow::anyhow!("node.toml: line 3").context("starting s3d"));
    assert_eq!(s3d_level(&line), "error", "{line}");
    assert!(
        line.contains("node.toml: line 3"),
        "the chain is said: {line}"
    );
}
