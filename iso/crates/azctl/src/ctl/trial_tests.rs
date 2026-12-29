//! The pure parts of TRIAL17 (the first dedicated server, iso/docs/RUNBOOKS.md): the boot disk and its data
//! partition, the provisioning script's environment, the TLS of a provisioned node and where its
//! health is probed before DNS, and that the image goes to the rescue system over SSH, never as a
//! URL. No Turso, no network.

use azlin_proto::node_toml::Tls;

use super::fleet::{self, BootDisk, Server};
use super::{providers, secrets};

fn dedicated() -> Server {
    Server::dedicated("dc1", "2345003")
}

fn vm() -> Server {
    Server::vm("vm1", "42")
}

// ---- the boot disk ------------------------------------------------------------------------------

#[test]
fn a_dedicated_server_needs_its_boot_disk_named_and_never_gets_sda_by_default() {
    let err = fleet::boot_disk(&dedicated(), None, false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("--boot-disk"), "{err}");
    let b = fleet::boot_disk(&dedicated(), Some("/dev/sdb"), false).unwrap();
    assert_eq!(b.device, "/dev/sdb");
    assert!(
        b.data,
        "a boot disk that is a 16 TB HDD: the rest of it holds data"
    );
    let by_id = "/dev/disk/by-id/ata-TOSHIBA_MG08ACA16TE_X0A0A0A0A";
    let b = fleet::boot_disk(&dedicated(), Some(by_id), true).unwrap();
    assert_eq!((b.device.as_str(), b.data), (by_id, false));
    assert!(
        fleet::boot_disk(&dedicated(), Some("sdb"), false).is_err(),
        "a /dev path"
    );
}

#[test]
fn a_cloud_server_boots_from_its_one_disk_without_a_data_partition() {
    let b = fleet::boot_disk(&vm(), None, false).unwrap();
    assert_eq!(
        b,
        BootDisk {
            device: "/dev/sda".into(),
            data: false,
            meta: None,
        }
    );
    assert_eq!(
        fleet::default_data_disks(&vm(), &b).unwrap(),
        vec!["/dev/sdb"]
    );
}

#[test]
fn a_dedicated_server_without_data_disk_is_refused_never_given_four_sata_disks() {
    // M59: a 12-disk box got /dev/sda..sdd silently; the disks are named or the run refuses
    let b = fleet::boot_disk(&dedicated(), Some("/dev/sdb"), false).unwrap();
    let err = fleet::default_data_disks(&dedicated(), &b)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("--data-disk") && err.contains("2345003"),
        "{err}"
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
        meta: None,
    };
    let sha = "ab".repeat(32);
    let env = fleet::script_env(&b, fleet::Labelled::Stop, &[], &sha, "console=ttyS1,115200");
    assert_eq!(
        env,
        format!("BOOT_DISK='/dev/sda' BOOT_DATA=1 KEEP_DATA=0 IMAGE_SHA256='{sha}' BOOT_ARGS='console=ttyS1,115200'")
    );
    let quoted = BootDisk {
        device: "/dev/disk/by-id/it's".into(),
        data: false,
        meta: None,
    };
    let env = fleet::script_env(&quoted, fleet::Labelled::Keep, &[], "", "");
    assert_eq!(
        env,
        "BOOT_DISK='/dev/disk/by-id/it'\\''s' BOOT_DATA=0 KEEP_DATA=1 IMAGE_SHA256='' BOOT_ARGS=''"
    );
}

/// `WIPE_LABELLED` is set for the labelled disks that go, after the metadata SSD when the server has
/// one (REVIEW28 C2-4 step C), and never together with the word that keeps them.
#[test]
fn the_script_is_told_wipe_labelled_only_when_the_labelled_disks_go() {
    let sha = "ab".repeat(32);
    let plain = BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: None,
    };
    assert_eq!(
        fleet::script_env(&plain, fleet::Labelled::Wipe, &[], &sha, ""),
        format!("BOOT_DISK='/dev/sda' BOOT_DATA=1 KEEP_DATA=0 IMAGE_SHA256='{sha}' BOOT_ARGS='' WIPE_LABELLED=1")
    );
    let with_ssd = BootDisk {
        meta: Some("/dev/nvme0n1".into()),
        ..plain.clone()
    };
    assert_eq!(
        fleet::script_env(&with_ssd, fleet::Labelled::Wipe, &[], &sha, ""),
        format!("BOOT_DISK='/dev/sda' BOOT_DATA=1 KEEP_DATA=0 IMAGE_SHA256='{sha}' BOOT_ARGS='' META_DISK='/dev/nvme0n1' WIPE_LABELLED=1")
    );
    // the other nodes' disks: node|serial pairs in one quoted word, before WIPE_LABELLED
    let foreign = [
        ("n2".to_string(), "wd-wcc4n0000002".to_string()),
        ("n3".to_string(), "st16000nm001g".to_string()),
    ];
    assert_eq!(
        fleet::script_env(&plain, fleet::Labelled::Wipe, &foreign, &sha, ""),
        format!("BOOT_DISK='/dev/sda' BOOT_DATA=1 KEEP_DATA=0 IMAGE_SHA256='{sha}' BOOT_ARGS='' FOREIGN_SERIALS='n2|wd-wcc4n0000002 n3|st16000nm001g' WIPE_LABELLED=1")
    );
    assert!(
        !fleet::script_env(&plain, fleet::Labelled::Stop, &[], &sha, "")
            .contains("FOREIGN_SERIALS"),
        "no list, no word"
    );
    // kept, or stopped at: no WIPE_LABELLED, the other words as before
    let kept = fleet::script_env(&plain, fleet::Labelled::Keep, &[], &sha, "");
    assert!(
        kept.contains("KEEP_DATA=1") && !kept.contains("WIPE_LABELLED"),
        "{kept}"
    );
    let stop = fleet::script_env(&plain, fleet::Labelled::Stop, &[], &sha, "");
    assert!(
        stop.contains("KEEP_DATA=0") && !stop.contains("WIPE_LABELLED"),
        "{stop}"
    );
}

/// REVIEW28 X-AR4-7: the rescue script's environment was spelled twice, in Rust (`script_env`) and
/// in bash (`NAME="${NAME:-..}"` at the top of the script), with nothing between them: a name added
/// to one half only was a word the script ignored, or a variable it stopped for ("BOOT_DISK is
/// required") that azctl never set. Every name azctl can set is one the script reads and every name
/// the script reads from its environment is one azctl sets; the ones the script requires (`:?`)
/// are in the smallest environment azctl builds. (The labels the script formats with are the other
/// half of that contract, `labels_pair` in azinit.) Mutation checks, written down: rename
/// `WIPE_LABELLED` in the script and the sets differ; drop `IMAGE_SHA256` from `script_env` and the
/// required name is missing from the smallest environment.
#[test]
fn rescue_env_pair() {
    use std::collections::BTreeSet;
    fn is_name(s: &str) -> bool {
        !s.is_empty()
            && s.starts_with(|c: char| c.is_ascii_uppercase())
            && s.chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    }
    // azctl's half: the names of `NAME=value` words
    let names = |env: &str| -> BTreeSet<String> {
        env.split_whitespace()
            .filter_map(|w| w.split_once('='))
            .filter(|(k, _)| is_name(k))
            .map(|(k, _)| k.to_string())
            .collect()
    };
    let biggest = BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: Some("/dev/nvme0n1".into()),
    };
    let smallest = BootDisk {
        device: "/dev/sda".into(),
        data: false,
        meta: None,
    };
    let set = names(&fleet::script_env(
        &biggest,
        fleet::Labelled::Wipe,
        &[("n2".to_string(), "wd-wcc4n1234567".to_string())],
        &"ab".repeat(32),
        "console=tty0 console=ttyS1,115200",
    ));
    let always = names(&fleet::script_env(
        &smallest,
        fleet::Labelled::Stop,
        &[],
        &"ab".repeat(32),
        "",
    ));
    // the script's half: the lines `NAME="${NAME:-default}"` / `NAME="${NAME:?why}"` at its top level
    let mut read = BTreeSet::new();
    let mut required = BTreeSet::new();
    for line in fleet::PROVISION_SCRIPT.lines() {
        let Some((name, rest)) = line.split_once("=\"${") else {
            continue;
        };
        let Some(after) = rest.strip_prefix(name).and_then(|r| r.strip_prefix(':')) else {
            continue;
        };
        if !is_name(name) {
            continue;
        }
        match after.chars().next() {
            Some('-') => {
                read.insert(name.to_string());
            }
            Some('?') => {
                read.insert(name.to_string());
                required.insert(name.to_string());
            }
            _ => {}
        }
    }
    assert!(
        read.len() >= 6,
        "the scan found the script's environment: {read:?}"
    );
    assert_eq!(
        set, read,
        "azctl sets (left) and the script reads (right) different names"
    );
    assert!(
        required.is_subset(&always),
        "the script requires {required:?} and the smallest environment azctl builds sets only {always:?}"
    );
    assert!(
        required.contains("BOOT_DISK") && required.contains("IMAGE_SHA256"),
        "{required:?}"
    );
}

// ---- provision-rescue.sh, run whole with its tools faked (REVIEW28 C6-TS2) ---------------------------

/// The rescue system's provisioning script as it runs there, with a folder of recorders in front
/// of `PATH`: every tool that writes, mounts, fetches or reboots notes its call in a log and does
/// nothing, `lsblk` and `readlink` answer what a one-disk box would, and a file stands for a
/// block device (`[ -b f ]` is `[ -f f ]` in the script's bash, through `BASH_ENV`). What the
/// script does is read from that log, so a `sha256sum -c` in a comment, or a `wget` that nothing
/// greps for, cannot pass for behaviour.
struct Rescue {
    dir: tempfile::TempDir,
}

/// The tools that change a disk, the boot, or the system: none may run before the image's hash is
/// checked.
const WRITERS: [&str; 9] = [
    "zstd",
    "dd",
    "sgdisk",
    "partprobe",
    "mkfs.xfs",
    "wipefs",
    "mount",
    "install",
    "reboot",
];

/// The tools that would fetch something from the network.
const FETCHERS: [&str; 7] = ["curl", "wget", "apt-get", "apt", "nc", "ftp", "rsync"];

impl Rescue {
    fn new() -> Rescue {
        use std::os::unix::fs::PermissionsExt;
        let r = Rescue {
            dir: tempfile::tempdir().unwrap(),
        };
        let bin = r.dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let tool = |name: &str, body: &str| {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/usr/bin/env bash\n{body}")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        // a recorder drains its stdin: it may be the end of a pipe
        let record = "echo \"$(basename \"$0\") $*\" >> \"$FAKE_LOG\"\ncat > /dev/null\n";
        for name in [
            "zstd",
            "dd",
            "sgdisk",
            "partprobe",
            "mkfs.xfs",
            "wipefs",
            "mount",
            "umount",
            "mkdir",
            "install",
            "sync",
            "reboot",
            "sleep",
            "scp",
            "ssh",
        ] {
            tool(name, record);
        }
        for name in FETCHERS {
            tool(
                name,
                "echo \"$(basename \"$0\") $*\" >> \"$FAKE_LOG\"\nexit 1\n",
            );
        }
        // the hash check: what it was asked to check, and the answer the test chose
        tool(
            "sha256sum",
            "echo \"sha256sum $* <$(cat)\" >> \"$FAKE_LOG\"\nexit \"${FAKE_SHA_RC:-0}\"\n",
        );
        // nothing found (2) unless a test says blkid fails (FAKE_BLKID_RC=4)
        tool("blkid", "exit \"${FAKE_BLKID_RC:-2}\"\n");
        // the labels a disk and its partitions carry (the script's own wall asks `LABEL,PARTLABEL`;
        // a server nothing was installed on has none), the partitions by path, the listing
        tool(
            "lsblk",
            "case \"$*\" in\n  *TYPE*) echo disk ;;\n  *\" SERIAL \"*) printf '%s\\n' \"${FAKE_SERIAL:-}\" ;;\n  *\" LABEL,PARTLABEL \"*) printf '%b' \"${FAKE_LABELS:-}\" ;;\n  *PARTLABEL*) printf '%s AZLINESP\\n%s azlin-data0\\n' \"$FAKE_ESP\" \"$FAKE_DATA_PART\"; [ -z \"${FAKE_EXTRA_PARTS:-}\" ] || awk -v n=\"$FAKE_EXTRA_PARTS\" 'BEGIN { for (i = 0; i < n; i++) printf \"/dev/fake%d fake-%d\\n\", i, i }' ;;\n  *) echo 'NAME SIZE ROTA TRAN MODEL SERIAL' ;;\nesac\n",
        );
        tool(
            "readlink",
            "for a in \"$@\"; do last=\"$a\"; done\necho \"$last\"\n",
        );
        // a file is a block device here
        std::fs::write(
            r.dir.path().join("env.sh"),
            "function [ { if builtin [ \"$1\" = \"-b\" ]; then builtin [ -f \"$2\" ]; else builtin [ \"$@\"; fi; }\n",
        )
        .unwrap();
        r
    }

    fn path(&self, name: &str) -> String {
        self.dir.path().join(name).display().to_string()
    }

    /// Runs the script on a new image, node.toml, boot disk and one data disk (files) with
    /// `env` added to the environment: (exit status, what it said, the log's lines).
    fn run(&self, env: &[(&str, &str)]) -> (i32, String, Vec<String>) {
        use std::process::{Command, Stdio};
        for f in ["image", "node.toml", "boot", "data1"] {
            std::fs::write(self.dir.path().join(f), f).unwrap();
        }
        let log = self.dir.path().join("calls.log");
        let _ = std::fs::remove_file(&log);
        let script = super::build::iso_dir()
            .unwrap()
            .join("image")
            .join("provision-rescue.sh");
        let mut cmd = Command::new("bash");
        cmd.arg(script)
            .args([
                self.path("image"),
                self.path("node.toml"),
                self.path("data1"),
            ])
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.path("bin")))
            .env("BASH_ENV", self.path("env.sh"))
            .env("FAKE_LOG", &log)
            .env("FAKE_ESP", self.path("esp-part"))
            .env("FAKE_DATA_PART", self.path("data-part"))
            .stdin(Stdio::null());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().expect("bash");
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        (
            out.status.code().unwrap_or(-1),
            said,
            calls.lines().map(String::from).collect(),
        )
    }

    /// The environment of a normal run.
    fn good(&self) -> Vec<(&'static str, String)> {
        vec![
            ("BOOT_DISK", self.path("boot")),
            ("IMAGE_SHA256", "ab".repeat(32)),
        ]
    }
}

fn with<'a>(
    good: &'a [(&'static str, String)],
    more: &'a [(&'a str, &'a str)],
) -> Vec<(&'a str, &'a str)> {
    good.iter()
        .map(|(k, v)| (*k, v.as_str()))
        .chain(more.iter().copied())
        .collect()
}

fn called(log: &[String], tool: &str) -> bool {
    log.iter()
        .any(|l| l.split_whitespace().next() == Some(tool))
}

/// Neither a missing boot disk nor a missing hash is guessed: the script stops, says which, and has
/// run nothing.
#[test]
fn c6_ts2_the_script_stops_without_a_boot_disk_or_the_images_hash_before_anything_runs() {
    let r = Rescue::new();
    let sha = "ab".repeat(32);
    let (code, said, log) = r.run(&[("IMAGE_SHA256", sha.as_str())]);
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("BOOT_DISK is required"), "{said}");
    assert!(log.is_empty(), "nothing ran: {log:?}");
    let boot = r.path("boot");
    let (code, said, log) = r.run(&[("BOOT_DISK", boot.as_str())]);
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("IMAGE_SHA256 is required"), "{said}");
    assert!(log.is_empty(), "nothing ran: {log:?}");
}

/// An image that is not the signed manifest's is not written: the hash is checked first, against
/// the file and the hash given, and none of the tools that write has run when it fails.
#[test]
fn c6_ts2_a_wrong_hash_stops_the_script_before_a_byte_is_written() {
    let r = Rescue::new();
    let good = r.good();
    let (code, said, log) = r.run(&with(&good, &[("FAKE_SHA_RC", "1")]));
    assert_ne!(code, 0, "{said}");
    assert!(said.contains("SHA-256"), "{said}");
    let asked = log
        .iter()
        .find(|l| l.starts_with("sha256sum"))
        .expect("the hash was checked");
    assert!(
        asked.contains("-c")
            && asked.contains(&format!("{}  {}", "ab".repeat(32), r.path("image"))),
        "against the file and the hash given: {asked}"
    );
    for tool in WRITERS {
        assert!(
            !called(&log, tool),
            "{tool} ran after a wrong hash: {log:?}"
        );
    }
}

/// An image that checks out goes onto the boot disk, then the backup GPT moves to the disk's end,
/// node.toml goes into the ESP, the data disk gets XFS, and the box reboots - in that order, and
/// with nothing fetched.
#[test]
fn c6_ts2_a_good_image_is_checked_then_written_to_the_boot_disk_and_the_node_reboots() {
    let r = Rescue::new();
    let (code, said, log) = r.run(&with(&r.good(), &[]));
    assert_eq!(code, 0, "{said}\n{log:?}");
    let at = |prefix: &str| {
        log.iter()
            .position(|l| l.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix:?} in {log:?}"))
    };
    let boot = r.path("boot");
    let (hash, image_to_disk, gpt, toml, xfs, reboot) = (
        at("sha256sum"),
        at(&format!("dd of={boot}")),
        at(&format!("sgdisk -e {boot}")),
        at(&format!(
            "install -m 0600 {} /mnt/esp/azlin/node.toml",
            r.path("node.toml")
        )),
        at(&format!(
            "mkfs.xfs -q -f -L azlin-data0 -m crc=1,finobt=1 {}",
            r.path("data1")
        )),
        at("reboot"),
    );
    assert!(hash < image_to_disk, "the hash is checked first: {log:?}");
    assert!(
        image_to_disk < gpt && gpt < toml && toml < xfs && xfs < reboot,
        "{log:?}"
    );
    assert!(
        called(&log, "zstd"),
        "the image is decompressed onto the disk: {log:?}"
    );
    // the only thing written with dd is the boot disk
    for l in log.iter().filter(|l| l.starts_with("dd ")) {
        assert!(l.contains(&format!("of={boot}")), "{l}");
    }
    for tool in FETCHERS {
        assert!(!called(&log, tool), "{tool} was called: {log:?}");
    }
    // the rescue system is not asked to copy anything from anywhere
    assert!(
        !called(&log, "scp") && !called(&log, "ssh"),
        "the script moves no file between machines: {log:?}"
    );
}

/// `BOOT_DATA=1`: the boot disk's rest becomes GPT partition 3 at the same sector every run
/// (`node move --keep-data` finds the filesystem where it left it), XFS azlin-data0, and the data
/// disks are numbered from 1.
#[test]
fn c6_ts2_the_boot_disk_s_data_partition_starts_where_it_always_did() {
    let r = Rescue::new();
    let (code, said, log) = r.run(&with(&r.good(), &[("BOOT_DATA", "1")]));
    assert_eq!(code, 0, "{said}\n{log:?}");
    let boot = r.path("boot");
    let part = format!("sgdisk -n 3:2097152:0 -t 3:8300 -c 3:azlin-data0 {boot}");
    assert!(log.contains(&part), "{log:?}");
    let gpt = log
        .iter()
        .position(|l| l == &format!("sgdisk -e {boot}"))
        .expect("the backup GPT moves");
    let made = log.iter().position(|l| l == &part).expect("partition 3");
    assert!(gpt < made, "{log:?}");
    let on_part = format!(
        "mkfs.xfs -q -f -L azlin-data0 -m crc=1,finobt=1 {}",
        r.path("data-part")
    );
    let next = format!(
        "mkfs.xfs -q -f -L azlin-data1 -m crc=1,finobt=1 {}",
        r.path("data1")
    );
    assert!(log.contains(&on_part), "{log:?}");
    assert!(log.contains(&next), "numbered from 1: {log:?}");
}
/// REVIEW28 C2-4 step C, B7-TS3: whatever azctl's registry says, the script has a wall of its own.
/// A server whose disk carries a node's label (a data disk's XFS label, the ESP's, a partition
/// name) is formatted only when the run says the server held a node that is gone
/// (`WIPE_LABELLED=1`); otherwise the whole script stops before any tool that writes ran. The
/// old script formatted whatever it was given.
#[test]
fn b7_ts3_a_disk_that_carries_a_nodes_label_stops_the_whole_script_before_anything_is_written() {
    let r = Rescue::new();
    for labels in [
        "azlin-data1 \\n",
        " AZLINESP\\nAZLINESP azlin-data0\\n",
        "azlin-meta \\n",
    ] {
        let (code, said, log) = r.run(&with(&r.good(), &[("FAKE_LABELS", labels)]));
        assert_ne!(code, 0, "{labels:?}: {said}");
        assert!(
            said.contains("carry a node's labels") && said.contains("WIPE_LABELLED=1"),
            "{labels:?}: {said}"
        );
        for tool in WRITERS {
            assert!(
                !called(&log, tool),
                "{tool} ran at a disk that belongs to a node ({labels:?}): {log:?}"
            );
        }
    }
    // the same server, the run says it held a node that is gone: formatted as before
    let (code, said, log) = r.run(&with(
        &r.good(),
        &[("FAKE_LABELS", "azlin-data1 \\n"), ("WIPE_LABELLED", "1")],
    ));
    assert_eq!(code, 0, "{said}\n{log:?}");
    assert!(
        called(&log, "mkfs.xfs") && called(&log, "reboot"),
        "{log:?}"
    );
    // a server nothing was installed on is no concern of the wall
    let (code, said, _) = r.run(&with(&r.good(), &[]));
    assert_eq!(code, 0, "{said}");
}

/// REVIEW28 B7-TS3: the script is run whole, with `blkid` failing (exit 4: a sick disk, a transient
/// error), under `KEEP_DATA=1`, where a probe that fails once read as "no label" and the disk was
/// formatted (B7-3): it stops, says what blkid did, and has run no tool that writes. The source
/// greps that stood for this (`contains("sgdisk -e")`) could not see it.
#[test]
fn b7_ts3_a_blkid_that_fails_stops_the_whole_script_under_keep_data_before_anything_is_written() {
    let r = Rescue::new();
    let (code, said, log) = r.run(&with(
        &r.good(),
        &[("KEEP_DATA", "1"), ("FAKE_BLKID_RC", "4")],
    ));
    assert_ne!(code, 0, "{said}\n{log:?}");
    assert!(said.contains("blkid exited 4"), "{said}");
    for tool in WRITERS {
        assert!(
            !called(&log, tool),
            "{tool} ran after a blkid that failed: {log:?}"
        );
    }
    // and blkid finding nothing (2) is the blank disk it always was: the same run goes on to
    // refuse only for what the disk holds, not for blkid
    let (_, said, _) = r.run(&with(&r.good(), &[("KEEP_DATA", "1")]));
    assert!(!said.contains("blkid exited"), "{said}");
}

/// REVIEW28 X-AR4-24: whatever the labels say and whichever flag is given, the whole script stops
/// before any tool that writes ran at a disk whose serial azctl knows as another node's
/// (FOREIGN_SERIALS, spelt in any case or padding); a serial that is nobody's, and no list, go on.
#[test]
fn x_ar4_24_a_disk_another_node_reported_stops_the_whole_script_before_anything_is_written() {
    let r = Rescue::new();
    for flags in [
        vec![],
        vec![("WIPE_LABELLED", "1")],
        vec![("KEEP_DATA", "1")],
    ] {
        let mut env = vec![
            ("FOREIGN_SERIALS", "n2|wd-wcc4n0000002"),
            ("FAKE_SERIAL", "  WD-WCC4N0000002 "),
        ];
        env.extend(flags.iter().copied());
        let (code, said, log) = r.run(&with(&r.good(), &env));
        assert_ne!(code, 0, "{flags:?}: {said}");
        assert!(
            said.contains("belong to other nodes") && said.contains("node n2's"),
            "{flags:?}: {said}"
        );
        for tool in WRITERS {
            assert!(
                !called(&log, tool),
                "{tool} ran at another node's disk ({flags:?}): {log:?}"
            );
        }
    }
    // a serial nobody reported, and no list at all: the script goes on
    let (code, said, log) = r.run(&with(
        &r.good(),
        &[
            ("FOREIGN_SERIALS", "n2|wd-wcc4n0000002"),
            ("FAKE_SERIAL", "SOMEONE-ELSES-0001"),
        ],
    ));
    assert_eq!(code, 0, "{said}\n{log:?}");
    let (code, said, _) = r.run(&with(&r.good(), &[("FAKE_SERIAL", "WD-WCC4N0000002")]));
    assert_eq!(code, 0, "{said}");
}

/// X-COORD-FLAKE-1: `x_ar4_24_...` failed once under load with "lsblk could not list the partitions of the
/// boot disk", and the fake `lsblk` was blamed ("exits 1 at the last step"). It was not the fake: the script's
/// own `part_by_label` listed the partitions with `printf '%s\n' "$out" | awk '... {print $1; exit}'` under
/// `set -o pipefail`, and awk leaves at the first match - the ESP is the first line - so a writer that still
/// had something left to write died of SIGPIPE (status 141), which pipefail made the lookup's status, and the
/// run stopped AFTER the image was written. Whether printf was done before awk left depended on the CPU the
/// two processes were given (12 failures of 2,400 calls beside a load average of 40 to 50, status 141 every
/// time). A listing longer than the pipe takes the timing out of it: the ESP is the first line, awk is gone
/// at once, and 20,000 more lines cannot have been written. The run must find the ESP in it, mount it and
/// install node.toml, and with `BOOT_DATA=1` find the data partition on the second line too. (RED on the
/// old lookup: the script says "lsblk could not list the partitions of ..." and exits 1, every time.)
#[test]
fn x_coord_flake_1_the_esp_and_the_data_partition_are_found_in_a_listing_longer_than_a_pipe() {
    let r = Rescue::new();
    let esp = r.path("esp-part");
    let (code, said, log) = r.run(&with(&r.good(), &[("FAKE_EXTRA_PARTS", "20000")]));
    assert_eq!(code, 0, "{said}\n{log:?}");
    assert!(!said.contains("could not list"), "{said}");
    assert!(
        log.contains(&format!("mount {esp} /mnt/esp")),
        "the ESP of the first line is the one mounted: {log:?}"
    );
    assert!(called(&log, "reboot"), "{log:?}");
    let (code, said, log) = r.run(&with(
        &r.good(),
        &[("FAKE_EXTRA_PARTS", "20000"), ("BOOT_DATA", "1")],
    ));
    assert_eq!(code, 0, "{said}\n{log:?}");
    let on_part = format!(
        "mkfs.xfs -q -f -L azlin-data0 -m crc=1,finobt=1 {}",
        r.path("data-part")
    );
    assert!(
        log.contains(&on_part),
        "the data partition of the second line is the one formatted: {log:?}"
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

/// A new server is written from the control database's verified copy, carried over SSH: what the
/// rescue system is handed is the image's hash and the boot arguments, never a URL (the script's
/// own run, above, fetches nothing and checks the hash first).
#[test]
fn node_provision_hands_the_rescue_system_a_hash_and_no_url() {
    let boot = BootDisk {
        device: "/dev/sda".into(),
        data: true,
        meta: None,
    };
    let env = fleet::script_env(
        &boot,
        fleet::Labelled::Stop,
        &[],
        "ab12",
        "console=tty0 console=ttyS1,115200",
    );
    assert!(env.contains("IMAGE_SHA256='ab12'"), "{env}");
    assert!(env.contains("BOOT_ARGS="), "{env}");
    assert!(
        !env.contains("://"),
        "no URL in what the script is given: {env}"
    );
}

// ---- the Cloudflare load balancer ---------------------------------------------------------------

fn node(
    id: i64,
    block_id: i64,
    ipv4: Option<&str>,
) -> super::signed::Signed<azlin_proto::control::Node> {
    super::signed::Signed::for_test(azlin_proto::control::Node {
        id,
        block_id,
        slot: id as u32,
        name: format!("n{id}"),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: format!("https://n{id}.s3-trial.azlin.io"),
        desired_release: None,
        created_at: 0,
        ipv4: ipv4.map(String::from),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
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
    let block = super::signed::Signed::for_test(azlin_proto::control::Block {
        id: 1,
        name: "b1".into(),
        endpoint: "https://b1.s3-trial.azlin.io".into(),
        box_pubkey: String::new(),
        k: 1,
        m: 0,
        created_at: 0,
        backend: "local".into(),
    });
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
    assert_eq!(
        (p.api_token.expose().as_str(), p.org.as_str()),
        ("t", "azlin")
    );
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

/// K10: `tls=0` on a remote host makes no local sqld: the JWT seed mints nothing for it.
#[test]
fn k10_a_remote_host_with_tls_off_is_not_a_local_sqld() {
    assert!(!fleet::local_sqld(Some(
        "libsql://db.example.com:8080?tls=0"
    )));
    assert!(!fleet::local_sqld(Some(
        "libsql://azlin-live-azlin.turso.io?tls=0"
    )));
    assert!(fleet::local_sqld(Some("libsql://127.0.0.1:8080?tls=0")));
}

// ---- the node's network ------------------------------------------------------------------------------

#[test]
fn a_dedicated_node_gets_a_static_32_and_a_virtual_node_dhcp() {
    let n = fleet::node_net(
        &dedicated(),
        "203.0.113.12",
        Some("2001:db8::2"),
        "203.0.113.1",
    );
    assert!(!n.dhcp);
    assert_eq!(n.addr, vec!["203.0.113.12/32", "2001:db8::2/64"]);
    assert_eq!(n.gateway4.as_deref(), Some("203.0.113.1"));
    assert_eq!(n.gateway6.as_deref(), Some("fe80::1"));
    let c = fleet::node_net(&vm(), "203.0.113.50", None, "ignored");
    assert!(c.dhcp && c.addr.is_empty() && c.gateway4.is_none());
}
