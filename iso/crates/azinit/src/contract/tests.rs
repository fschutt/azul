//! The pair tests of the contract module (ARCH28 RF28; REVIEW28 X-AR4-1 to X-AR4-5). Each drives the
//! real producer of an interface against its real consumer, and each says in its comment which
//! change to either half it is expected to fail on (reasoned when the test was written;
//! the RUN step applies the changes).
//!
//! The names are the ones `azlin_proto::interfaces::INTERFACES` lists. The pair tests of the
//! interfaces that carry files and settings between init and its children (the hand-over
//! directory, the node.toml requests, the firewall's peers, node.toml, the log ring, DHCP, mkfs,
//! the children) are in `pairs.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

use azlin_proto::node_toml::labels::{
    self, DataLabel, DiskName, BLANK_HEAD, DATA_PREFIX, DATA_START_SECTOR, ESP, META,
};
use azlin_proto::pins::{gate, source};
use azlin_proto::units::Secs;

use super::exit::{
    code_of, finish, CrashWindow, ExitClass, Fault, CRASH_LOOP_STARTS, EX_CONFIG, EX_FAILED,
    EX_LOCKS, EX_SOFTWARE, EX_TEMPFAIL,
};
use super::requests::{InitRequest, Refused, CONTENT_MAX};

/// The repository's root.
fn repo() -> PathBuf {
    gate::repo()
}

/// The lines (from 1) of `code` (a file's [`gate::code`]) that hold a string literal `pred` takes.
fn string_literal_lines(code: &str, pred: impl Fn(&str) -> bool) -> Vec<usize> {
    let (toks, _) = source::lex_spans(code);
    toks.iter()
        .filter_map(|(t, span)| match t {
            source::Tok::Str(s) if pred(s) => Some(code[..span.start].matches('\n').count() + 1),
            _ => None,
        })
        .collect()
}

// ---- exit: how an s3d run ends, as init reads it -----------------------------------------------

/// The codes are the sysexits(3) ones, spelled here: a release that changes one is a protocol
/// decision, because init of one slot reads the exits of s3d of the same slot only, but a rollback
/// reads an older init's idea of a newer s3d.
#[test]
fn the_exit_codes_are_the_sysexits_ones() {
    assert_eq!(
        (EX_SOFTWARE, EX_TEMPFAIL, EX_LOCKS, EX_CONFIG, EX_FAILED),
        (70, 75, 77, 78, 1)
    );
}

#[test]
fn an_exit_code_is_clean_environment_or_a_fault_of_the_release() {
    for (code, class) in [
        (Some(0), ExitClass::Clean),
        (Some(75), ExitClass::Environment),
        (Some(78), ExitClass::Environment),
        // a start that hangs for ever is the release's fault, never "the environment" (AR4)
        (Some(70), ExitClass::ReleaseFault),
        (Some(1), ExitClass::ReleaseFault),
        (Some(2), ExitClass::ReleaseFault),
        (Some(101), ExitClass::ReleaseFault),
        (Some(137), ExitClass::ReleaseFault),
        // killed by a signal (the liveness kill, the OOM killer, a crash)
        (None, ExitClass::ReleaseFault),
    ] {
        assert_eq!(ExitClass::of(code), class, "exit {code:?}");
    }
}

/// REVIEW28 B5-4 / X-AR4-1: init recorded every exit of s3d in one window and rolled the release
/// back after five, so a node.toml that did not parse, a control plane that never answered or a data
/// directory that was not this node's rolled a release back that had done nothing wrong. Driven
/// through the window the supervisor feeds (`CrashWindow::record_exit`): ten exits of the
/// environment or the configuration count for nothing; five faults of the release are the crash
/// loop. Mutation check (written down, not run: the RUN step applies it): count every exit in `record_exit` (drop the
/// `counts` test) and the first assertion fails.
#[test]
fn an_environment_exit_does_not_count_toward_a_rollback() {
    let at = Secs::new(1_000);
    let mut w = CrashWindow::default();
    for _ in 0..CRASH_LOOP_STARTS * 2 {
        assert!(!w.record_exit(at, Some(EX_TEMPFAIL)));
        assert!(!w.record_exit(at, Some(EX_CONFIG)));
        assert!(
            !w.record_exit(at, Some(0)),
            "a clean end is no failed start"
        );
    }
    assert_eq!(w.count(at), 0, "an environment exit counted");
    // the faults of the release do
    for code in [Some(1), Some(70), None, Some(2), Some(139)] {
        assert!(w.record_exit(at, code), "exit {code:?}");
    }
    assert_eq!(w.count(at), CRASH_LOOP_STARTS);
    // and a failed spawn is the release's (it has no exit to classify)
    let mut spawn = CrashWindow::default();
    spawn.record(at);
    assert_eq!(spawn.count(at), 1);
    // the window forgets: a fault older than ten minutes is none
    assert_eq!(w.count(Secs::new(1_000 + 601)), 0);
}

/// The supervisor itself, with a real child process for each exit code: the code a child ends
/// with is classified by `on_child_exit` as the window counts it. (Linux: init is Linux-only.)
#[cfg(target_os = "linux")]
#[test]
fn the_supervisor_counts_the_exit_it_reaps_by_its_class() {
    use crate::init::supervisor::Supervisor;
    use rustix::process::{waitpid, Pid, WaitOptions};
    for (code, counted) in [(0, 0), (1, 1), (70, 1), (75, 0), (78, 0)] {
        let mut s = Supervisor::s3d("/run/azlin/node.toml", &[], &Default::default());
        let child = Command::new("sh")
            .args(["-c", &format!("exit {code}")])
            .spawn()
            .expect("sh starts");
        let pid = i32::try_from(child.id()).expect("a pid");
        s.child = Some(child);
        let reaped = waitpid(Pid::from_raw(pid), WaitOptions::empty())
            .expect("waitpid")
            .expect("the child ended");
        assert!(s.on_child_exit(pid, reaped.1), "the supervisor's own child");
        assert_eq!(
            s.crashes.count(Secs::new(crate::init::liveness::mono())),
            counted,
            "exit {code}"
        );
    }
}

/// A minimal node.toml of node 7.
fn node_toml(extra: &str) -> String {
    format!(
        "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n{extra}"
    )
}

/// REVIEW28 B5-4 / X-AR4-1: what the start of s3d returns for each cause the work order names, as the
/// code `finish` turns it into. Settings that do not read, and a node.toml that is missing or does not
/// parse, are the configuration's (78); a data directory that cannot be used is the environment's (75),
/// and so is none named at all (init starts s3d without one while no disk is mounted); locks that do
/// not close have a code of their own (77); anything else (a bad command line, an unclassified error)
/// is the release's (1). Mutation check (written down, not run: the RUN step applies it): return 1
/// instead of 75 from `finish` for a `Fault::Environment` and the assertion for `start` fails.
#[tokio::test]
async fn the_start_of_s3d_maps_each_known_error_to_its_code() {
    use crate::contract::started::{read_settings, StoreSettings};
    let dir = tempfile::tempdir().expect("a temp dir");
    let read = |p: &Path| finish(crate::s3d::load_node_toml(p).map(|_| 0));

    // node.toml is not there
    assert_eq!(read(&dir.path().join("none.toml")), EX_CONFIG);
    // node.toml does not parse
    let garbled = dir.path().join("garbled.toml");
    std::fs::write(&garbled, "this is [not toml").expect("written");
    assert_eq!(read(&garbled), EX_CONFIG);
    // the settings init wrote do not read
    let settings = read_settings::<StoreSettings>(&b"{\"node\""[..]);
    assert_eq!(finish(settings.map(|_| 0)), EX_CONFIG);
    // a command line a node of the test cluster does not know is a fault of whoever built it
    let words = crate::s3d::parse_args(&["--no-such-flag".into()]);
    assert_eq!(finish(words.map(|_| 0)), EX_FAILED);
    // a lock that does not close: the release's, with a code that says so
    assert_eq!(finish(Err(Fault::locks("Landlock"))), EX_LOCKS);
    assert_eq!(ExitClass::of(Some(EX_LOCKS)), ExitClass::ReleaseFault);

    // `start`: a data directory that cannot be made (below a regular file) is the environment's
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").expect("written");
    let cfg = node_of_seven;
    let args = |data_dirs: Vec<PathBuf>| crate::s3d::Args {
        node_toml: dir.path().join("node.toml"),
        data_dirs,
        fast_raft: false,
        max_volume_bytes: crate::s3d::store::DEFAULT_MAX_VOLUME,
        release: None,
        kind: crate::s3d::BUILD,
    };
    let err = crate::s3d::start(cfg(), args(vec![file.join("azlin-data0")]))
        .await
        .err()
        .expect("a start without a usable data directory fails");
    assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
    assert_eq!(finish(Err(err)), EX_TEMPFAIL);
    // none named at all: the disks are not there yet (X-DELTA-NODE-INIT-14), not a wrong node.toml
    let err = crate::s3d::start(cfg(), args(Vec::new()))
        .await
        .err()
        .expect("a start without data directories fails");
    assert_eq!(code_of(&err), EX_TEMPFAIL, "{err:#}");
}

/// A node of id 7 with no data directories of its own.
fn node_of_seven() -> azlin_proto::node_toml::NodeToml {
    azlin_proto::node_toml::NodeToml::parse(&node_toml("")).expect("a minimal node.toml parses")
}

/// The interface `exit`: the REAL producer (the errors the start of s3d returns, turned into a
/// code by `finish`, the function the binary's `main` ends every role with) against the REAL
/// consumer (`CrashWindow::record_exit`, what the supervisor calls with the code it reaped). Each
/// cause the work order names must reach the window as the class the work order gives it. Mutation
/// checks, written down, not run (the RUN step applies them): `finish` returning 1 for every error (the old
/// `run_on`), or `record_exit` counting every class, each turn the test red.
#[tokio::test]
async fn exit_classes_pair() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let missing = dir.path().join("none.toml");
    let configuration = finish(crate::s3d::load_node_toml(&missing).map(|_| 0));
    let file = dir.path().join("a-file");
    std::fs::write(&file, "x").expect("written");
    let environment = finish(
        crate::s3d::start(
            node_of_seven(),
            crate::s3d::Args {
                node_toml: dir.path().join("node.toml"),
                data_dirs: vec![file.join("azlin-data0")],
                fast_raft: false,
                max_volume_bytes: crate::s3d::store::DEFAULT_MAX_VOLUME,
                release: None,
                kind: crate::s3d::BUILD,
            },
        )
        .await
        .map(|_| 0),
    );
    let release = finish(Err(anyhow::anyhow!("an error nobody classified")));
    let hung = EX_SOFTWARE;
    let at = Secs::new(5);
    let mut w = CrashWindow::default();
    for (what, code, counts) in [
        ("a node.toml that does not read", configuration, false),
        ("a data directory that is unusable", environment, false),
        ("an error nobody classified", release, true),
        ("a start step that hangs for ever", hung, true),
    ] {
        assert_eq!(
            w.record_exit(at, Some(code)),
            counts,
            "{what}: s3d exits {code}"
        );
    }
    assert_eq!((configuration, environment, release), (78, 75, 1));
    // a Fault travels through context added on the way up
    let wrapped = Fault::environment("the disks are not this node's").context("starting s3d");
    assert_eq!(code_of(&wrapped), EX_TEMPFAIL);
}

// ---- health-dir: init's readings and answers for s3d -----------------------------------------

/// The interface `health-dir` (REVIEW28 B7-15, X-AR4-27): the REAL producers in init (the disk
/// health reader's file, the blank list, the labels of the node, the answer to a format) against
/// the REAL readers in s3d (`HealthFiles::read`, `blank_list_in`, `labels_answer_in`, the answer
/// read as `after_format` reads it), each in a directory of the test's own, and the request that
/// goes the other way (`HealthFiles::request` against the reader's `take_requests_in`). The
/// scenario is B7-15: a format cut off leaves a disk with the label `azlin-data5` and no file
/// system; init lists it, and s3d gives the next disk `azlin-data6` where it gave `azlin-data5`
/// again, to be refused by init every time. Mutation checks, written down, not run (the RUN step applies them): name a
/// file differently in one half (`{label}.jsn` in `smartd::write_in`), or leave the labels out of
/// `labels_in_use`, and the test fails.
#[cfg(target_os = "linux")]
#[test]
fn health_dir_pair() {
    use crate::init::census::{Census, Probed, Seen, Xfs};
    use crate::s3d::health::{
        format_answer_path_in, labels_in_use, next_data_label, FormatAnswer, HealthFiles,
        HealthRequest, LabelState,
    };
    let dir = tempfile::tempdir().expect("a temp dir");
    let requests = tempfile::tempdir().expect("a temp dir");
    // a node: data disks 0 to 4 mounted, a disk whose format was cut off, a blank disk
    let p = |name: &str, seen: Seen| Probed {
        name: name.into(),
        whole: true,
        seen,
    };
    let data = |label: &str| Seen::Read {
        xfs: Some(Xfs::labelled(label)),
        fat: None,
        blank: Some(false),
    };
    let mut devices: Vec<Probed> = (0..5)
        .map(|n| {
            p(
                &format!("sd{}", (b'a' + n as u8) as char),
                data(&format!("azlin-data{n}")),
            )
        })
        .collect();
    devices.push(p("sdm", data("azlin-data5")));
    devices.push(p(
        "sdn",
        Seen::Read {
            xfs: None,
            fat: None,
            blank: Some(true),
        },
    ));
    let census = Census {
        devices,
        silent: Vec::new(),
    };
    let mounted: Vec<String> = (0..5).map(|n| format!("/data/azlin-data{n}")).collect();
    let at = azlin_proto::units::UnixSecs::new(1_790_000_000);

    // the labels of the node: init writes, s3d reads
    let mounted_devs: Vec<String> = (0..5)
        .map(|n| format!("sd{}", (b'a' + n as u8) as char))
        .collect();
    crate::init::disks::publish_labels_into(dir.path(), &census, &mounted, &mounted_devs, at);
    let answer = crate::s3d::inventory::labels_answer_in(dir.path()).expect("s3d reads the labels");
    assert_eq!(answer.at, at);
    assert_eq!(answer.disks.len(), 6);
    let cut_off = answer
        .disks
        .iter()
        .find(|d| d.label == "azlin-data5")
        .expect("the cut-off disk is listed");
    assert_eq!(
        (cut_off.dev.as_str(), cut_off.state),
        ("sdm", LabelState::Unmounted)
    );
    // B7-15: the next label, from what s3d has open and from what init lists
    let open: Vec<String> = (0..5).map(|n| format!("azlin-data{n}")).collect();
    assert_eq!(
        next_data_label(&open).as_deref(),
        Some("azlin-data5"),
        "from the open disks alone: the label init refuses every time"
    );
    assert_eq!(
        next_data_label(&labels_in_use(&open, Some(&answer))).as_deref(),
        Some("azlin-data6")
    );
    assert_eq!(
        labels_in_use(&open, None),
        open,
        "an init that lists nothing changes nothing"
    );

    // the blank disks, answering a rescan
    crate::init::format::publish_blank_into(dir.path(), &census, "1790000000-1")
        .expect("the blank list is written");
    let blank = crate::s3d::inventory::blank_list_in(dir.path()).expect("s3d reads the blank list");
    assert_eq!(blank.disks, ["sdn"]);
    assert_eq!(blank.rescan, "1790000000-1");

    // the answer to a format
    crate::init::format::answer_in(dir.path(), "sdn", "azlin-data6", Some("not blank".into()));
    let raw = crate::util::safe_fs::read_regular(&format_answer_path_in(dir.path(), "sdn"), 65536)
        .expect("s3d reads init's answer");
    let said: FormatAnswer = serde_json::from_slice(&raw).expect("a FormatAnswer");
    assert_eq!(
        (
            said.disk.as_str(),
            said.label.as_str(),
            said.ok,
            said.error.as_deref()
        ),
        ("sdn", "azlin-data6", false, Some("not blank"))
    );

    // a disk's reading, and the request for a fresh one
    let reading = azlin_proto::disklife::health::DiskHealth {
        label: "azlin-data3".into(),
        dev: "sdd".into(),
        ..Default::default()
    };
    crate::init::smartd::write_in(dir.path(), "azlin-data3", &reading);
    let files = HealthFiles::at(dir.path(), requests.path());
    match files.read(&dir.path().join("azlin-data3")) {
        azlin_proto::outcome::Read::Found(h) => assert_eq!(h.dev, "sdd"),
        other => panic!("s3d does not read init's reading: {other:?}"),
    }
    let ask = HealthRequest::ReadNow {
        label: "azlin-data3".into(),
    };
    files.request(&ask).expect("s3d leaves the request");
    assert_eq!(
        crate::init::smartd::take_requests_in(requests.path()),
        [ask]
    );
}

// ---- admin-from: the one rule of the admin port's ranges ---------------------------------------

/// The interface `admin-from` (REVIEW28 B2-4, C2-6; ARCH28 RF21, AR4-1 step 6): the REAL producer
/// (s3d reads a `POST /admin/firewall` body with `firewall_ask` and writes the list into node.toml
/// with `ConfigRequest::apply`) against the REAL consumer (init's `plan_for` reading that
/// node.toml). A list s3d takes for a build is a list init applies in full, with nothing said about
/// it; a list s3d refuses, put into node.toml by hand, opens the admin port to no more than the
/// rule allows for that build. Mutation checks, written down, not run (the RUN step applies them): leave the
/// `covers_half` test out of `AdminFrom::parse` (the whole internet is accepted by s3d and the first
/// assertion of the refused branch fails), or put `parse_cidr4` back into `plan_for` (a /1 pair
/// opens the admin port in a release build).
#[cfg(target_os = "linux")]
#[test]
fn admin_from_pair() {
    use crate::init::firewall::plan_for;
    use crate::s3d::admin::ConfigRequest;
    use crate::s3d::netops::firewall_ask;
    use azlin_proto::netops::{AdminFrom, Build};
    let strings = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
    let seventeen: Vec<String> = (0..17).map(|i| format!("10.{i}.0.0/16")).collect();
    let lists: Vec<(&str, Vec<String>)> = vec![
        (
            "a range and a host",
            strings(&["198.51.100.0/24", "192.0.2.7"]),
        ),
        (
            "a quarter and a /24",
            strings(&["64.0.0.0/2", "198.51.100.0/24"]),
        ),
        ("sixteen ranges", seventeen[..16].to_vec()),
        ("empty", Vec::new()),
        ("the whole internet", strings(&["0.0.0.0/0"])),
        ("two halves", strings(&["0.0.0.0/1", "128.0.0.0/1"])),
        ("one half", strings(&["128.0.0.0/1"])),
        ("a name", strings(&["office"])),
        ("an IPv6 range", strings(&["2001:db8::/32"])),
        (
            "a good entry and a bad one",
            strings(&["198.51.100.0/24", "bogus"]),
        ),
        ("seventeen ranges", seventeen),
    ];
    let base = node_toml("[firewall]\nenabled = true\n");
    for (what, list) in &lists {
        for build in [Build::Release, Build::Dev] {
            let release = build == Build::Release;
            let body = serde_json::json!({"enabled": true, "admin_from": list}).to_string();
            let said = format!("{what} ({build:?})");
            match firewall_ask(body.as_bytes(), build) {
                Ok(ask) => {
                    // s3d takes it: it is written as it is, and init applies exactly that
                    let written = ConfigRequest {
                        id: "pair".into(),
                        firewall: Some(ask.change.clone()),
                        ..Default::default()
                    }
                    .apply(&base)
                    .expect("node.toml takes the change");
                    let node = azlin_proto::node_toml::NodeToml::parse(&written).expect("parses");
                    let plan = plan_for(&node, release);
                    let rule = AdminFrom::parse(list, build).expect("the rule took it too");
                    assert_eq!(plan.admin_from, rule.ranges(), "{said}");
                    assert_eq!(plan.admin_anyone, rule.is_empty(), "{said}");
                    assert!(
                        !plan.warnings.iter().any(|w| w.contains("admin_from")),
                        "{said}: init says something about a list s3d took: {:?}",
                        plan.warnings
                    );
                }
                Err(_) => {
                    // s3d refuses it; written by hand, init opens no more than the rule allows
                    let quoted: Vec<String> = list.iter().map(|e| format!("{e:?}")).collect();
                    let by_hand = node_toml(&format!(
                        "[firewall]\nenabled = true\nadmin_from = [{}]\n",
                        quoted.join(", ")
                    ));
                    let node = azlin_proto::node_toml::NodeToml::parse(&by_hand).expect("parses");
                    let plan = plan_for(&node, release);
                    let kept: Vec<String> = plan
                        .admin_from
                        .iter()
                        .map(|(net, len)| format!("{net}/{len}"))
                        .collect();
                    if release {
                        assert!(
                            kept.is_empty() || AdminFrom::parse(&kept, build).is_ok(),
                            "{said}: init opens {kept:?}, which the rule refuses"
                        );
                    }
                    assert!(
                        !plan.admin_anyone || list.is_empty(),
                        "{said}: a list that names ranges opened the port to anyone"
                    );
                    for range in &kept {
                        assert!(
                            AdminFrom::parse(std::slice::from_ref(range), Build::Dev).is_ok(),
                            "{said}: {range}"
                        );
                    }
                }
            }
        }
    }
}

// ---- files: the names under /run/azlin ---------------------------------------------------------

/// The names are the ones the image has always used: init of one slot and s3d of the same slot
/// agree through the constants, but a rollback and a rolling hand-over put an older half beside a
/// newer one, so a rename is a protocol decision and this list is where it is taken.
#[test]
fn the_names_under_run_azlin_are_the_ones_the_image_has_always_used() {
    use super::files::{self, next};
    for (got, want) in [
        (files::RUN_DIR, "/run/azlin"),
        (files::NODE_TOML, "/run/azlin/node.toml"),
        (files::LOGSHIP_DIR, "/run/azlin/logship"),
        (files::LOGSHIP_ALLOW, "/run/azlin/logship/allow"),
        (files::SHIPPED, "/run/azlin/logship/shipped"),
        (files::LOG_RING, "/run/azlin/log"),
        (files::DISK_RINGS, "/run/azlin/ring"),
        (files::DISK_REQUESTS, "/run/azlin/disks"),
        (files::HEALTH_DIR, "/run/azlin/health"),
        (files::CONFIG_DIR, "/run/azlin/config"),
        (files::FIREWALL_DIR, "/run/azlin/firewall"),
        (files::PEERS_FILE, "/run/azlin/firewall/peers.json"),
        (files::NET_STATUS, "/run/azlin/health/netx.json"),
        (next::DIR, "/run/azlin/next"),
        (files::BLANK_DISKS, "blank-disks.json"),
        (files::LABELS, "labels.json"),
        (next::READY, "ready"),
        (next::FAILED, "failed"),
        (next::KERNEL, "kernel"),
        (next::DOWNGRADE, "downgrade.sig"),
        (next::MANIFEST, "manifest.json"),
        (next::MANIFEST_SIG, "manifest.sig"),
        (next::APPROVALS, "approvals"),
        (next::APPROVERS, "approvers.json"),
    ] {
        assert_eq!(got, want);
    }
    // the peers file is in the peers directory, the files of a directory under it
    assert!(files::PEERS_FILE.starts_with(files::FIREWALL_DIR));
    assert!(files::SHIPPED.starts_with(files::LOGSHIP_DIR));
    assert!(files::LOGSHIP_ALLOW.starts_with(files::LOGSHIP_DIR));
    assert!(files::NET_STATUS.starts_with(files::HEALTH_DIR));
}

/// The modules that used to define a name hold the contract's (a literal put back there with a
/// slip in it would be a second name for the file).
#[test]
fn the_modules_that_used_to_define_a_name_hold_the_contract_s() {
    use super::files::{self, next};
    assert_eq!(crate::s3d::upgrade::NEXT_DIR, next::DIR);
    assert_eq!(crate::s3d::upgrade::DOWNGRADE_FILE, next::DOWNGRADE);
    assert_eq!(crate::s3d::upgrade::MANIFEST_FILE, next::MANIFEST);
    assert_eq!(crate::s3d::upgrade::MANIFEST_SIG_FILE, next::MANIFEST_SIG);
    assert_eq!(crate::s3d::upgrade::APPROVALS_FILE, next::APPROVALS);
    assert_eq!(crate::s3d::upgrade::APPROVERS_FILE, next::APPROVERS);
    assert_eq!(crate::s3d::disks::REQUEST_DIR, files::DISK_REQUESTS);
    assert_eq!(crate::s3d::health::HEALTH_DIR, files::HEALTH_DIR);
    assert_eq!(crate::s3d::health::BLANK_FILE, files::BLANK_DISKS);
    assert_eq!(crate::s3d::admin::CONFIG_DIR, files::CONFIG_DIR);
    assert_eq!(crate::s3d::netops::PEERS_DIR, files::FIREWALL_DIR);
    assert_eq!(crate::s3d::netops::PEERS_FILE, files::PEERS_FILE);
    assert_eq!(crate::s3d::netops::STATUS_FILE, files::NET_STATUS);
    assert_eq!(
        crate::util::logging::LOGSHIP_ALLOW_FILE,
        files::LOGSHIP_ALLOW
    );
}

/// REVIEW28 X-AR4-3: the `/run/azlin` paths are spelt once, in `contract/files.rs`. Another
/// literal of one in the code of azinit (tests aside) is a second name for the file, and
/// `every_run_azlin_path_belongs_to_an_interface` (azlin-proto) would let it through when it
/// spells an interface's path.
#[test]
fn run_azlin_paths_are_spelt_only_in_the_contract() {
    const ROOTS: [gate::Root; 1] = [gate::Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    let files = gate::files(&ROOTS);
    // the finder works: it takes a planted path and not a clean one
    assert_eq!(
        string_literal_lines("fn a() {\n let p = \"/run/azlin/x\";\n}\n", |s| s
            .starts_with("/run/azlin")),
        vec![2]
    );
    assert!(
        string_literal_lines("fn a() { let p = \"/data/x\"; }", |s| s
            .starts_with("/run/azlin"))
        .is_empty()
    );
    let mut stray = Vec::new();
    for f in &files {
        if f.rel == "iso/crates/azinit/src/contract/files.rs" {
            continue;
        }
        for line in string_literal_lines(&f.text, |s| s.starts_with("/run/azlin")) {
            stray.push(format!("{}:{line}: {}", f.rel, f.source_line(line)));
        }
    }
    assert!(
        stray.is_empty(),
        "paths under /run/azlin spelt outside contract/files.rs:\n{}",
        stray.join("\n")
    );
}

/// REVIEW28 X-AR4-3: the files of the hand-over (`ready`, `failed`, `kernel`, `downgrade.sig`, the
/// manifest, its signature, the approvals and the approver lists) were literals on both sides of
/// `/run/azlin/next`. A path built on one of those words in the code of azinit (tests aside) is a
/// second spelling; the words are `contract::files::next`'s.
#[test]
fn the_hand_over_files_are_named_by_the_contract_alone() {
    const ROOTS: [gate::Root; 1] = [gate::Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    let words: Vec<&str> = vec![
        super::files::next::READY,
        super::files::next::FAILED,
        super::files::next::KERNEL,
        super::files::next::DOWNGRADE,
        super::files::next::MANIFEST,
        super::files::next::MANIFEST_SIG,
        super::files::next::APPROVALS,
        super::files::next::APPROVERS,
    ];
    // `.join("<word>")`: a file of a directory named by hand
    let joined = |code: &str| -> Vec<usize> {
        let (toks, _) = source::lex_spans(code);
        toks.windows(4)
            .filter_map(|w| match (&w[0].0, &w[1].0, &w[2].0, &w[3].0) {
                (
                    source::Tok::Ident(j),
                    source::Tok::Punct('('),
                    source::Tok::Str(s),
                    source::Tok::Punct(')'),
                ) if j == "join" && words.contains(&s.as_str()) => {
                    Some(code[..w[0].1.start].matches('\n').count() + 1)
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        joined("fn a() {\n let p = dir.join(\"ready\");\n}\n"),
        vec![2]
    );
    assert!(joined("fn a() { let p = dir.join(NAME); let q = dir.join(\"other\"); }").is_empty());
    let mut stray = Vec::new();
    for f in gate::files(&ROOTS) {
        if f.rel == "iso/crates/azinit/src/contract/files.rs" {
            continue;
        }
        for line in joined(&f.text) {
            stray.push(format!("{}:{line}: {}", f.rel, f.source_line(line)));
        }
    }
    assert!(
        stray.is_empty(),
        "a hand-over file named by hand (use contract::files::next):\n{}",
        stray.join("\n")
    );
}

// ---- requests: the commands s3d leaves for init ------------------------------------------------

fn data(label: &str) -> DataLabel {
    DataLabel::parse(label).expect("a data label")
}

fn disk(name: &str) -> DiskName {
    DiskName::parse(name).expect("a whole disk's name")
}

/// Every request, with the file it is on disk: the spellings init has always read (an old s3d under
/// a new init, the first minutes of a hand-over, are the same files).
fn all_requests() -> Vec<(InitRequest, &'static str, &'static str)> {
    vec![
        (
            InitRequest::Rescan {
                token: "1790000000-3".into(),
            },
            "rescan",
            "1790000000-3",
        ),
        (
            InitRequest::Rescan {
                token: String::new(),
            },
            "rescan",
            "",
        ),
        (
            InitRequest::Umount {
                label: data("azlin-data3"),
            },
            "umount-azlin-data3",
            "",
        ),
        (
            InitRequest::Format {
                disk: disk("sdm"),
                label: data("azlin-data12"),
            },
            "format-sdm",
            "azlin-data12",
        ),
        (
            InitRequest::Format {
                disk: disk("nvme1n1"),
                label: data("azlin-data3"),
            },
            "format-nvme1n1",
            "azlin-data3",
        ),
    ]
}

#[test]
fn a_request_is_the_file_init_has_always_read_and_reads_back_as_itself() {
    for (req, name, content) in all_requests() {
        assert_eq!(req.file_name(), name);
        assert_eq!(req.content(), content.as_bytes(), "{name}");
        assert_eq!(InitRequest::parse(name, content.as_bytes()), Ok(req));
    }
    // the trailing newline a hand-written request has is no part of the label
    assert_eq!(
        InitRequest::parse("format-sdm", b"azlin-data12\n"),
        Ok(InitRequest::Format {
            disk: disk("sdm"),
            label: data("azlin-data12")
        })
    );
}

/// What init's old `parse::format_request` refused, and what the work order adds: a misspelt name
/// is a refusal that names it (it was consumed silently), a disk that is a partition or a path, a
/// label that is no data label's, a token of anything but plain characters, content that does not
/// read.
#[test]
fn a_misspelt_or_malformed_request_is_refused_not_dropped() {
    let unknown = |name: &str| {
        assert_eq!(
            InitRequest::parse(name, b""),
            Err(Refused::UnknownName(name.to_string())),
            "{name}"
        );
    };
    for name in [
        "frmat-sdb",
        "rescan2",
        "umount",
        "format",
        "mount-azlin-data1",
        "",
        "RESCAN",
    ] {
        unknown(name);
    }
    let malformed = |name: &str, content: &[u8]| {
        assert!(
            matches!(
                InitRequest::parse(name, content),
                Err(Refused::Malformed(_))
            ),
            "{name} {:?}",
            String::from_utf8_lossy(content)
        );
    };
    malformed("format-sdm1", b"azlin-data3"); // a partition
    malformed("format-../sda", b"azlin-data3");
    malformed("format-sdm", b"rootfs");
    malformed("format-sdm", b"");
    malformed("format-sdm", b"azlin-data123");
    malformed("format-sdm", &[0xff, 0xfe]);
    malformed("umount-azlin-data123", b"");
    malformed("umount-../etc", b"");
    malformed("umount-azlin-meta", b"");
    malformed("rescan", b"a token with spaces");
    malformed("rescan", &vec![b'1'; CONTENT_MAX as usize + 1]);
    malformed("rescan", &[0xff]);
    // a content that did not read: a refusal for the requests that take content, not an empty one
    let unread: std::io::Result<Vec<u8>> = Err(std::io::Error::other("injected"));
    assert!(matches!(
        InitRequest::parse_read("rescan", &unread),
        Err(Refused::Malformed(_))
    ));
    assert!(matches!(
        InitRequest::parse_read("format-sdb", &unread),
        Err(Refused::Malformed(_))
    ));
    // the others never look at their content
    assert_eq!(
        InitRequest::parse_read("umount-azlin-data1", &unread),
        Ok(InitRequest::Umount {
            label: data("azlin-data1")
        })
    );
    assert_eq!(
        InitRequest::parse_read("frmat-sdb", &unread),
        Err(Refused::UnknownName("frmat-sdb".into()))
    );
    // the words a refusal says name the request
    let said = InitRequest::parse("frmat-sdb", b"")
        .unwrap_err()
        .to_string();
    assert!(said.contains("frmat-sdb"), "{said}");
}

/// The interface `init-requests`: the REAL producer (`s3d::disks::send_to_init_in`, the writer every
/// s3d request goes through, staging file and rename included) against the REAL consumer (init's
/// `pending_in`, the reader of its request loop). Every request s3d can make comes out as the same
/// typed request, a file s3d never made is refused by name, and a request still being written is
/// left alone. Mutation checks, written down, not run (the RUN step applies them): write the file under another name in
/// `send_to_init_in` (`format!("{what}.req")`) and every request comes out `UnknownName`; spell
/// `FORMAT_PREFIX` differently on one side only is impossible, it is one constant (the golden
/// spellings above pin it).
#[cfg(target_os = "linux")]
#[test]
fn init_requests_pair() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for (req, _, _) in all_requests() {
        crate::s3d::disks::send_to_init_in(dir.path(), &req).expect("s3d leaves the request");
    }
    let found = crate::init::disks::pending_in(dir.path());
    let mut got: Vec<InitRequest> = found
        .iter()
        .map(|p| p.request.clone().expect("a request init takes"))
        .collect();
    // the two rescans share one file name: the second replaced the first
    let mut want: Vec<InitRequest> = all_requests()
        .into_iter()
        .map(|(r, _, _)| r)
        .filter(|r| {
            *r != InitRequest::Rescan {
                token: "1790000000-3".into(),
            }
        })
        .collect();
    let key = |r: &InitRequest| r.file_name();
    got.sort_by_key(key);
    want.sort_by_key(key);
    assert_eq!(got, want);
    // a file s3d never wrote is refused by name, and the health reader's and a staged one are not init's
    std::fs::write(dir.path().join("frmat-sdb"), "azlin-data9").expect("written");
    std::fs::write(dir.path().join("health-azlin-data1"), "").expect("written");
    std::fs::write(
        dir.path().join("rescan.0123456789abcdef.0.new"),
        "being written",
    )
    .expect("written");
    let again = crate::init::disks::pending_in(dir.path());
    let refused: Vec<&str> = again
        .iter()
        .filter(|p| p.request.is_err())
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(refused, ["frmat-sdb"]);
    assert_eq!(
        again.len(),
        want.len() + 1,
        "{:?}",
        again.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
}

/// REVIEW28 X-AR4-2: s3d's requests to init are typed values on both sides. No string literal of a
/// request's spelling (`rescan`, `format-..`, `umount-..`) stands in the code of azinit outside
/// `contract/requests.rs`, so a producer or a consumer that builds or matches one by hand is a
/// finding of this gate (a spelling in a test, in the health reader's own `health-`/`selftest-`
/// words, or in a comment is none).
#[test]
#[allow(non_snake_case)]
fn request_init_takes_only_an_InitRequest() {
    const ROOTS: [gate::Root; 1] = [gate::Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    // a request's file name has no space; an answer file (`format-<disk>.json`, in init's own
    // directory) and a sentence ("rescan: 2 new disks") are other things
    let spelt = |s: &str| {
        !s.contains(' ')
            && !s.ends_with(".json")
            && (s == super::requests::RESCAN
                || s.starts_with(super::requests::FORMAT_PREFIX)
                || s.starts_with(super::requests::UMOUNT_PREFIX))
    };
    // the finder takes its planted spellings and not its clean ones
    for planted in ["\"format-sdb\"", "\"umount-{label}\"", "\"rescan\""] {
        let src = format!("fn a() {{\n let n = {planted};\n}}\n");
        assert_eq!(string_literal_lines(&src, spelt), vec![2], "{planted}");
    }
    for clean in [
        "\"health-azlin-data1\"",
        "\"selftest-sdb\"",
        "\"format\"",
        "\"rescan: 2 new disks\"",
        "\"format-sdb.json\"",
    ] {
        let src = format!("fn a() {{\n let n = {clean};\n}}\n");
        assert!(string_literal_lines(&src, spelt).is_empty(), "{clean}");
    }
    let mut stray = Vec::new();
    for f in gate::files(&ROOTS) {
        if f.rel == "iso/crates/azinit/src/contract/requests.rs" {
            continue;
        }
        for line in string_literal_lines(&f.text, spelt) {
            stray.push(format!("{}:{line}: {}", f.rel, f.source_line(line)));
        }
    }
    assert!(
        stray.is_empty(),
        "an init request spelt by hand (use contract::requests::InitRequest):\n{}",
        stray.join("\n")
    );
}

// ---- labels: the one rule of a node's disk labels ----------------------------------------------

/// The rescue script, sourced (its guard returns before it reads an argument), so only its
/// functions and the block of labels at its top run: `snippet` in a bash that sourced it, with
/// `tools` first on the PATH. (exit status, stdout, stderr).
fn in_script(tools: Option<&Path>, env: &[(&str, &str)], snippet: &str) -> (i32, String, String) {
    let script = repo().join("iso/image/provision-rescue.sh");
    let path = match tools {
        Some(t) => format!(
            "{}:{}",
            t.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
        None => std::env::var("PATH").unwrap_or_default(),
    };
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(format!(
            "set -euo pipefail; source '{}'; {snippet}",
            script.display()
        ))
        .env("PATH", path)
        .env("DISK_STATE_RETRY_SLEEP", "0");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let o = cmd.output().expect("bash runs");
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
    )
}

/// A `blkid` that answers from a table, one line per device: `<path> <exit status> <output, \n
/// escaped>`; a device not in the table is "nothing found" (2).
fn fake_blkid(dir: &Path, table: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(dir.join("blkid.table"), table).expect("the table");
    let tool = bin.join("blkid");
    std::fs::write(
        &tool,
        "#!/usr/bin/env bash\ndev=\"${*: -1}\"\nwhile read -r d rc out; do\n  if [ \"$d\" = \"$dev\" ]; then [ -n \"${out:-}\" ] && printf '%b\\n' \"$out\"; exit \"$rc\"; fi\ndone < \"$FAKE_BLKID_TABLE\"\nexit 2\n",
    )
    .expect("the tool");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("executable");
    bin
}

/// A `size`-byte "disk" of zeros with one non-zero byte at `at` (none: all zero).
fn disk_file(dir: &Path, name: &str, size: usize, at: Option<usize>) -> (PathBuf, Vec<u8>) {
    let mut bytes = vec![0u8; size];
    if let Some(at) = at {
        bytes[at] = 0x55;
    }
    let p = dir.join(name);
    std::fs::write(&p, &bytes).expect("a disk file");
    (p, bytes)
}

/// The interface `labels` (REVIEW28 X-AR4-4, X-AR4-5): the REAL producer of the rule (azlin-proto's
/// `labels`, which init and s3d call) against the REAL consumer that cannot call Rust, the rescue
/// script, sourced. (1) the block of constants at the top of the script is the Rust constants;
/// (2) the label a blank disk gets from the script's plan is the label `lowest_free_of` gives, one
/// disk after the other; (3) the script says a disk is blank exactly where `disk_is_blank` does,
/// at the first and last byte of the megabyte at each end. Mutation checks, written down and run
/// by hand: change `BLANK_BYTES` to 65536 in the script (3 fails at the byte just past 64 KiB), or
/// number the formatted disks by position in `plan_data_disks` (2 fails on the gap), or change
/// `DATA_START_SECTOR` (1 fails).
#[test]
fn labels_pair() {
    // (1) the constants
    let (code, out, err) = in_script(
        None,
        &[],
        "echo \"$ESP_LABEL|$DATA_PREFIX|$META_LABEL|$DATA_START|$BLANK_BYTES\"",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.trim(),
        format!(
            "{ESP}|{DATA_PREFIX}|{META}|{DATA_START_SECTOR}|{}",
            BLANK_HEAD.get()
        )
    );
    // (2) the lowest free label, one blank disk after the other, around two kept ones
    let dir = tempfile::tempdir().expect("a temp dir");
    let disks: Vec<(PathBuf, Vec<u8>)> = ["blank-a", "kept-1", "blank-b", "kept-0", "blank-c"]
        .iter()
        .map(|n| disk_file(dir.path(), n, 2 * BLANK_HEAD.to_usize() + 4096, None))
        .collect();
    let table = format!(
        "{} 0 TYPE=xfs\\nLABEL={DATA_PREFIX}1\n{} 0 TYPE=xfs\\nLABEL={DATA_PREFIX}0\n",
        disks[1].0.display(),
        disks[3].0.display()
    );
    let bin = fake_blkid(dir.path(), &table);
    let list: Vec<String> = disks.iter().map(|d| d.0.display().to_string()).collect();
    let (code, out, err) = in_script(
        Some(&bin),
        &[("FAKE_BLKID_TABLE", &dir.path().join("blkid.table").display().to_string())],
        &format!(
            "KEEP_DATA=1 TAKEN='' plan_data_disks {}; for i in \"${{!PLAN_DEV[@]}}\"; do echo \"${{PLAN_ACT[$i]}} $(basename \"${{PLAN_DEV[$i]}}\") ${{PLAN_LABEL[$i]}}\"; done",
            list.join(" ")
        ),
    );
    assert_eq!(code, 0, "{err}");
    let mut taken: Vec<String> = vec![format!("{DATA_PREFIX}1"), format!("{DATA_PREFIX}0")];
    let mut want = Vec::new();
    for name in ["blank-a", "kept-1", "blank-b", "kept-0", "blank-c"] {
        if name.starts_with("kept") {
            let label = format!("{DATA_PREFIX}{}", name.trim_start_matches("kept-"));
            want.push(format!("keep {name} {label}"));
        } else {
            let label = labels::lowest_free_of(&taken)
                .expect("a free label")
                .to_string();
            taken.push(label.clone());
            want.push(format!("format {name} {label}"));
        }
    }
    assert_eq!(out.lines().collect::<Vec<_>>(), want, "{err}");
    // (3) blank at both ends, byte by byte at the edges of the two megabytes
    let size = 3 * BLANK_HEAD.to_usize();
    let n = BLANK_HEAD.to_usize();
    for (what, at) in [
        ("all zero", None),
        ("first byte", Some(0)),
        ("last byte of the head", Some(n - 1)),
        ("first byte past the head", Some(n)),
        ("last byte before the tail", Some(size - n - 1)),
        ("first byte of the tail", Some(size - n)),
        ("last byte", Some(size - 1)),
    ] {
        let (path, bytes) = disk_file(dir.path(), "probe", size, at);
        let rust = labels::disk_is_blank(&bytes[..n], &bytes[size - n..]);
        let (code, out, err) = in_script(
            Some(&bin),
            &[(
                "FAKE_BLKID_TABLE",
                &dir.path().join("blkid.table").display().to_string(),
            )],
            &format!("disk_state '{}'", path.display()),
        );
        assert_eq!(code, 0, "{what}: {err}");
        assert_eq!(
            out.trim() == "blank",
            rust,
            "{what}: the script says {out:?}"
        );
    }
}

/// Lines of a shell script that are code: whole-line comments and a trailing ` #` comment cut (a
/// `${x#y}` is no comment: no space before the `#`).
fn script_code(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with('#'))
        .map(|(i, l)| {
            let code = match l.find(" #") {
                Some(at) => &l[..at],
                None => l,
            };
            (i + 1, code.to_string())
        })
        .collect()
}

/// REVIEW28 X-AR4-4: the labels are spelt once in the rescue script, in its block at the top
/// (`ESP_LABEL=`, `DATA_PREFIX=`, `META_LABEL=`), which `labels_pair` holds to the Rust constants.
/// Anywhere else in its code a literal is a second copy. The image scripts that cannot take the
/// constants from azctl (they run on a build host) are held to them here, by name and by count.
#[test]
fn the_script_spells_no_label_literal() {
    let literal = |l: &str| l.contains(ESP) || l.contains(DATA_PREFIX) || l.contains(META);
    let script = std::fs::read_to_string(repo().join("iso/image/provision-rescue.sh"))
        .expect("the rescue script");
    let mut stray = Vec::new();
    let mut block = 0;
    for (n, l) in script_code(&script) {
        if !literal(&l) {
            continue;
        }
        if ["ESP_LABEL=", "DATA_PREFIX=", "META_LABEL="]
            .iter()
            .any(|d| l.starts_with(d))
        {
            block += 1;
        } else {
            stray.push(format!("provision-rescue.sh:{n}: {}", l.trim()));
        }
    }
    assert_eq!(block, 3, "the block of labels at the top of the script");
    assert!(
        stray.is_empty(),
        "a label literal outside the block:\n{}",
        stray.join("\n")
    );
    // the image builder: the ESP's label twice (the file system's and the partition's), no other
    let mkdisk = std::fs::read_to_string(repo().join("iso/image/mkdisk.sh")).expect("mkdisk.sh");
    let spelt: Vec<String> = script_code(&mkdisk)
        .into_iter()
        .filter(|(_, l)| literal(l))
        .map(|(_, l)| l)
        .collect();
    assert_eq!(spelt.len(), 2, "{spelt:?}");
    assert!(spelt[0].contains(&format!("-v {ESP} ")), "{}", spelt[0]);
    assert!(spelt[1].contains(&format!("-c 2:{ESP} ")), "{}", spelt[1]);
    // the dev data images are named by the prefix and a number
    let mkdata = std::fs::read_to_string(repo().join("iso/image/mkdata.sh")).expect("mkdata.sh");
    let named: Vec<String> = script_code(&mkdata)
        .into_iter()
        .filter(|(_, l)| literal(l) && !l.contains("-L"))
        .map(|(_, l)| l)
        .collect();
    assert!(named.is_empty(), "{named:?}");
    assert!(
        script_code(&mkdata)
            .iter()
            .any(|(_, l)| l.contains(&format!("-L \"{DATA_PREFIX}$i\""))),
        "mkdata.sh labels its images {DATA_PREFIX}<n>"
    );
}

/// The size in bytes of `20M`/`300M`/`1G` as `truncate -s` reads it.
fn truncate_size(arg: &str) -> u64 {
    let (n, unit) = arg.split_at(arg.len() - 1);
    let n: u64 = n.parse().expect("a number");
    n * match unit {
        "K" => 1 << 10,
        "M" => 1 << 20,
        "G" => 1 << 30,
        other => panic!("a unit {other}"),
    }
}

/// REVIEW28 X-AR4-4 (`DATA_START=2097152` against the image's 256 MiB ESP): the disk image ends
/// before the boot disk's data partition begins, whatever either number was when the other was
/// written. The image `mkdisk.sh` makes (`truncate -s <size> "$IMG"`) and the ESP in it (offset
/// 2 MiB, `truncate -s <size> "$ESP"`) are read from the script.
#[test]
fn the_image_ends_before_the_data_partition() {
    let mkdisk = std::fs::read_to_string(repo().join("iso/image/mkdisk.sh")).expect("mkdisk.sh");
    let size_of = |var: &str| -> u64 {
        script_code(&mkdisk)
            .iter()
            .find_map(|(_, l)| {
                let rest = l.trim().strip_prefix("truncate -s ")?;
                let (size, target) = rest.split_once(' ')?;
                (target.trim() == format!("\"${var}\"")).then(|| truncate_size(size))
            })
            .unwrap_or_else(|| panic!("mkdisk.sh: no `truncate -s <size> \"${var}\"`"))
    };
    let (image, esp) = (size_of("IMG"), size_of("ESP"));
    let offset = script_code(&mkdisk)
        .iter()
        .find_map(|(_, l)| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("seek="))
                .and_then(|n| n.parse::<u64>().ok())
        })
        .expect("mkdisk.sh: `dd .. seek=<MiB>`")
        << 20;
    assert!(
        offset + esp <= image,
        "the ESP ({esp} at {offset}) is inside the image ({image})"
    );
    assert!(
        image <= DATA_START_SECTOR * 512,
        "the image ({image} bytes) ends after sector {DATA_START_SECTOR}, where the data partition begins"
    );
    assert_eq!(
        DATA_START_SECTOR * 512,
        1 << 30,
        "the data partition starts at 1 GiB"
    );
}

/// X-DELTA-NODE-INIT-29: RUNBOOKS.md and COMMANDS2.md named `azlin.metadata_url=` on the kernel line as
/// a source of node.toml, and init reads only `azlin.slot` and `azlin.soak` from it (the parameter
/// is listed open in HARDCODED.md): an operator followed the line and the node idled without a
/// node.toml. A kernel parameter a document names (`azlin.<name>=`) is one the code reads
/// (`cmdline_value("azlin.<name>")`) or the line that names it says that init does not read it
/// (yet). The words are the finding's: a document that lies is a defect, and this is the check that
/// reads it. RED by reasoning: both lines named the parameter and said nothing of init.
///
/// X-DELTA-REDIRECT-1, the property (redirect rule R2, ARCH29 9.10.10; the architecture section that keeps
/// it is planning/architecture.md 2.2, the push join): a document of SHIPPED behaviour names no kernel
/// parameter init does not read. `COMMANDS2.md` is no such document: it is the TARGET SPEC of the commands,
/// written to planning/architecture.md (2.2: the kernel line `azlin.node=`, `azlin.ip=`, ...), and it names
/// parameters today's init does not read by design, so it is not scanned (it was, and the test went red when
/// the spec named `azlin.node=`: 2026-11-14, `join-code` row, COMMANDS2.md:162). The scanned documents are the
/// ones that say what THIS release does: RUNBOOKS.md and HARDCODED.md (the values fixed in code; its row of
/// `azlin.metadata_url=` says the parameter is not read). A document of shipped behaviour that names a
/// parameter init does not read still fails here; to scan another, add it to `docs`.
#[test]
fn x_delta_node_init_29_a_document_names_no_kernel_parameter_that_init_does_not_read() {
    const ROOTS: [gate::Root; 1] = [gate::Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    }];
    let mut read: Vec<String> = Vec::new();
    for f in gate::files(&ROOTS) {
        let mut rest = f.source.as_str();
        while let Some(at) = rest.find("cmdline_value(\"azlin.") {
            let after = &rest[at + "cmdline_value(\"".len()..];
            if let Some(end) = after.find('"') {
                read.push(after[..end].to_string());
            }
            rest = &rest[at + 1..];
        }
    }
    for known in ["azlin.slot", "azlin.soak"] {
        assert!(
            read.iter().any(|r| r == known),
            "the scan finds the parameters the code reads: {read:?}"
        );
    }
    // the documents of SHIPPED behaviour; COMMANDS2.md (the target spec, which names planned parameters
    // on purpose) is not one of them: see the doc comment above (X-DELTA-REDIRECT-1)
    let docs = [
        ("RUNBOOKS.md", include_str!("../../../../docs/RUNBOOKS.md")),
        (
            "HARDCODED.md",
            include_str!("../../../../docs/HARDCODED.md"),
        ),
    ];
    let mut named = 0;
    for (doc, text) in docs {
        for (n, line) in text.lines().enumerate() {
            let mut rest = line;
            while let Some(at) = rest.find("azlin.") {
                let tail = &rest[at..];
                let name: String = tail
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase() || *c == '.' || *c == '_')
                    .collect();
                if tail[name.len()..].starts_with('=') {
                    named += 1;
                    let says_so = ["not read", "does not read"]
                        .iter()
                        .any(|w| line.contains(w));
                    assert!(
                        read.contains(&name) || says_so,
                        "{doc}:{}: names the kernel parameter {name}=, which init does not read, and does not say so: {line}",
                        n + 1
                    );
                }
                rest = &tail[1..];
            }
        }
    }
    assert!(named >= 2, "the documents name kernel parameters ({named})");
}
