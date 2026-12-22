//! provision-rescue.sh with its tools faked: a `blkid` whose answer each test chooses, an `lsblk`
//! that lists what the test says, disks that are files. The script is sourced (its guard returns
//! before it reads an argument), so only its functions run (REVIEW28 B7-3: `blkid ... || true`
//! turned every error into "no label", and `node move --keep-data` formatted a data disk because
//! blkid could not read it).

use std::path::{Path, PathBuf};
use std::process::Command;

struct Rescue {
    dir: tempfile::TempDir,
}

impl Rescue {
    fn new() -> Rescue {
        let r = Rescue {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(r.dir.path().join("bin")).unwrap();
        std::fs::write(r.dir.path().join("blkid.table"), "").unwrap();
        // one line per device: "<path> <exit status> <output, \n escaped>"; a device not in the
        // table is "nothing found" (2)
        r.tool(
            "blkid",
            "dev=\"${*: -1}\"\nwhile read -r d rc out; do\n  if [ \"$d\" = \"$dev\" ]; then [ -n \"${out:-}\" ] && printf '%b\\n' \"$out\"; exit \"$rc\"; fi\ndone < \"$FAKE_BLKID_TABLE\"\nexit 2\n",
        );
        // a device in the labels table answers its row ("<path> <exit status> <output>", as the
        // blkid table does); anything else gets the one answer the test chose
        r.tool(
            "lsblk",
            "dev=\"${*: -1}\"\ncase \"$*\" in\n  *\" SERIAL \"*)\n    if [ -f \"${FAKE_SERIAL_TABLE:-}\" ]; then\n      while read -r d rc out; do\n        if [ \"$d\" = \"$dev\" ]; then [ -n \"${out:-}\" ] && printf '%s\\n' \"$out\"; exit \"$rc\"; fi\n      done < \"$FAKE_SERIAL_TABLE\"\n    fi\n    exit 0 ;;\nesac\nif [ -f \"${FAKE_LSBLK_TABLE:-}\" ]; then\n  while read -r d rc out; do\n    if [ \"$d\" = \"$dev\" ]; then [ -n \"${out:-}\" ] && printf '%b\\n' \"$out\"; exit \"$rc\"; fi\n  done < \"$FAKE_LSBLK_TABLE\"\nfi\nprintf '%b' \"${FAKE_LSBLK:-}\"\nexit \"${FAKE_LSBLK_RC:-0}\"\n",
        );
        // anything that writes: the plan must call none of them
        for writer in ["mkfs.xfs", "sgdisk", "wipefs", "zstd", "mount"] {
            r.tool(
                writer,
                "echo \"$0 $*\" >> \"$FAKE_WRITES\"\ncat > /dev/null\n",
            );
        }
        r
    }

    fn tool(&self, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let p = self.dir.path().join("bin").join(name);
        std::fs::write(&p, format!("#!/usr/bin/env bash\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A 2 MiB "disk" of zeros with `head` at its start and `tail` at its end.
    fn disk(&self, name: &str, head: &[u8], tail: &[u8]) -> PathBuf {
        let mut b = vec![0u8; 2 << 20];
        b[..head.len()].copy_from_slice(head);
        let n = b.len();
        b[n - tail.len()..].copy_from_slice(tail);
        let p = self.dir.path().join(name);
        std::fs::write(&p, b).unwrap();
        p
    }

    /// What the fake blkid answers for `disk`.
    fn blkid(&self, disk: &Path, exit: i32, out: &str) {
        use std::io::Write;
        let t = self.dir.path().join("blkid.table");
        let mut f = std::fs::OpenOptions::new().append(true).open(t).unwrap();
        writeln!(f, "{} {exit} {out}", disk.display()).unwrap();
    }

    /// `disk` carries an XFS with `label`, as blkid sees it.
    fn xfs(&self, disk: &Path, label: &str) {
        self.blkid(disk, 0, &format!("TYPE=xfs\\nLABEL={label}"));
    }

    /// What the fake `lsblk -rno LABEL,PARTLABEL` prints for `disk` and its partitions (one line
    /// each, `\n` between them), and its exit status.
    fn labels(&self, disk: &Path, exit: i32, out: &str) {
        use std::io::Write;
        let t = self.dir.path().join("lsblk.table");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(t)
            .unwrap();
        writeln!(f, "{} {exit} {out}", disk.display()).unwrap();
    }

    /// What the fake `lsblk -dno SERIAL` prints for `disk`, and its exit status.
    fn serial(&self, disk: &Path, exit: i32, serial: &str) {
        use std::io::Write;
        let t = self.dir.path().join("serial.table");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(t)
            .unwrap();
        writeln!(f, "{} {exit} {serial}", disk.display()).unwrap();
    }

    /// What the writing tools were called with, one line each.
    fn writes(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("writes.log")).unwrap_or_default()
    }

    /// `snippet` in a bash that sourced the script: (exit status, stdout, stderr). `lsblk` is what
    /// the fake lsblk prints and `lsblk_rc` its exit status.
    fn run_with(&self, lsblk: &str, lsblk_rc: i32, snippet: &str) -> (i32, String, String) {
        let script = super::build::iso_dir()
            .unwrap()
            .join("image")
            .join("provision-rescue.sh");
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = Command::new("bash")
            .arg("-c")
            .arg(format!(
                "set -euo pipefail; source '{}'; {snippet}",
                script.display()
            ))
            .env("PATH", path)
            .env("DISK_STATE_RETRY_SLEEP", "0")
            .env("FAKE_BLKID_TABLE", self.dir.path().join("blkid.table"))
            .env("FAKE_LSBLK_TABLE", self.dir.path().join("lsblk.table"))
            .env("FAKE_SERIAL_TABLE", self.dir.path().join("serial.table"))
            .env("FAKE_WRITES", self.dir.path().join("writes.log"))
            .env("FAKE_LSBLK", lsblk)
            .env("FAKE_LSBLK_RC", lsblk_rc.to_string())
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into(),
            String::from_utf8_lossy(&o.stderr).into(),
        )
    }

    fn run(&self, lsblk: &str, snippet: &str) -> (i32, String, String) {
        self.run_with(lsblk, 0, snippet)
    }
}

/// The plan as lines "keep|format <disk name> <label>".
const PRINT: &str = r#"for i in "${!PLAN_DEV[@]}"; do echo "${PLAN_ACT[$i]} $(basename "${PLAN_DEV[$i]}") ${PLAN_LABEL[$i]}"; done"#;

fn plan(r: &Rescue, keep: &str, taken: &str, disks: &[&Path]) -> (i32, String, String) {
    let list: Vec<String> = disks.iter().map(|d| d.display().to_string()).collect();
    r.run(
        "",
        &format!(
            "KEEP_DATA={keep} TAKEN='{taken}' plan_data_disks {}; {PRINT}",
            list.join(" ")
        ),
    )
}

#[test]
fn keep_data_never_formats_a_disk_blkid_cannot_read() {
    let r = Rescue::new();
    let kept = r.disk("kept", b"", b"");
    r.xfs(&kept, "azlin-data1");
    let sick = r.disk("sick", b"", b"");
    r.blkid(&sick, 4, "");
    let (code, out, err) = plan(&r, "1", "", &[&kept, &sick]);
    assert_ne!(code, 0, "{out}{err}");
    assert!(
        err.contains("sick") && err.contains("blkid exited 4"),
        "{err}"
    );
    assert!(
        !out.contains("format"),
        "nothing is planned for a disk that did not read: {out}"
    );
}

#[test]
fn keep_data_never_formats_a_disk_with_a_damaged_superblock() {
    let r = Rescue::new();
    // libblkid identifies nothing (the checksum is wrong) but the bytes are there: xfs_repair's,
    // not ours
    let hurt = r.disk("hurt", b"XFSB\x00\x00\x10\x00 garbage", b"");
    r.blkid(&hurt, 2, "");
    let (code, out, err) = plan(&r, "1", "", &[&hurt]);
    assert_ne!(code, 0, "{out}{err}");
    assert!(err.contains("not blank"), "{err}");
    let tail = r.disk("tail", b"", b"left over");
    r.blkid(&tail, 2, "");
    assert_ne!(
        plan(&r, "1", "", &[&tail]).0,
        0,
        "data in the last MiB only"
    );
}

#[test]
fn keep_data_numbers_the_blank_disks_from_the_labels_no_kept_disk_carries() {
    let r = Rescue::new();
    let (k2, b1, k3, b2) = (
        r.disk("k2", b"", b""),
        r.disk("b1", b"", b""),
        r.disk("k3", b"", b""),
        r.disk("b2", b"", b""),
    );
    r.xfs(&k2, "azlin-data2");
    r.xfs(&k3, "azlin-data3");
    let (code, out, err) = plan(&r, "1", "", &[&k2, &b1, &k3, &b2]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "keep k2 azlin-data2",
            "format b1 azlin-data0",
            "keep k3 azlin-data3",
            "format b2 azlin-data1"
        ]
    );
    // the boot disk's partition is azlin-data0
    let out = plan(&r, "1", "azlin-data0", &[&k2, &b1, &k3, &b2]).1;
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "keep k2 azlin-data2",
            "format b1 azlin-data1",
            "keep k3 azlin-data3",
            "format b2 azlin-data4"
        ]
    );
}

#[test]
fn without_keep_data_every_disk_is_formatted_from_the_first_label() {
    // the old behaviour, pinned: a fresh provision formats everything, whatever blkid says
    let r = Rescue::new();
    let (a, b, c) = (
        r.disk("a", b"", b""),
        r.disk("b", b"", b""),
        r.disk("c", b"", b""),
    );
    r.blkid(&b, 4, "");
    r.xfs(&c, "azlin-data7");
    let (code, out, err) = plan(&r, "0", "", &[&a, &b, &c]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "format a azlin-data0",
            "format b azlin-data1",
            "format c azlin-data2"
        ]
    );
    // with the boot disk's partition as azlin-data0, the data disks start at 1
    let out = plan(&r, "0", "azlin-data0", &[&a, &b, &c]).1;
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "format a azlin-data1",
            "format b azlin-data2",
            "format c azlin-data3"
        ]
    );
}

#[test]
fn two_disks_with_one_label_stop_the_run() {
    let r = Rescue::new();
    let (a, b) = (r.disk("a", b"", b""), r.disk("b", b"", b""));
    r.xfs(&a, "azlin-data2");
    r.xfs(&b, "azlin-data2");
    let (code, _, err) = plan(&r, "1", "", &[&a, &b]);
    assert_ne!(code, 0);
    assert!(
        err.contains("two disks carry the label azlin-data2"),
        "{err}"
    );
    // the boot disk's partition holds azlin-data0 already
    let c = r.disk("c", b"", b"");
    r.xfs(&c, "azlin-data0");
    let (code, _, err) = plan(&r, "1", "azlin-data0", &[&c]);
    assert_ne!(code, 0);
    assert!(
        err.contains("two disks carry the label azlin-data0"),
        "{err}"
    );
}

#[test]
fn a_disk_with_another_label_or_file_system_is_not_formatted() {
    let r = Rescue::new();
    let backup = r.disk("backup", b"", b"");
    r.xfs(&backup, "backup");
    let (code, _, err) = plan(&r, "1", "", &[&backup]);
    assert_ne!(code, 0);
    assert!(err.contains("not an azlin data disk"), "{err}");
    let meta = r.disk("meta", b"", b"");
    r.xfs(&meta, "azlin-meta");
    assert_ne!(
        plan(&r, "1", "", &[&meta]).0,
        0,
        "azlin-meta in a data slot"
    );
    let ext4 = r.disk("ext4", b"", b"");
    r.blkid(&ext4, 0, "TYPE=ext4\\nLABEL=backup");
    let (code, _, err) = plan(&r, "1", "", &[&ext4]);
    assert_ne!(code, 0);
    assert!(err.contains("type 'ext4'"), "{err}");
}

#[test]
fn the_boot_disks_data_partition_is_not_formatted_because_blkid_failed() {
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    let part = r.disk("boot3", b"", b"");
    r.blkid(&part, 4, "");
    let lsblk = format!(
        "{b}\\n{b}1 AZLINESP\\n{p} azlin-data0\\n",
        b = boot.display(),
        p = part.display()
    );
    let (code, _, err) = r.run(
        &lsblk,
        &format!(
            "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=1; plan_boot_data",
            b = boot.display()
        ),
    );
    assert_ne!(code, 0);
    assert!(err.contains("not formatting it"), "{err}");
}

#[test]
fn the_boot_disks_data_partition_is_kept_only_when_it_is_seen() {
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    let part = r.disk("boot3", b"", b"");
    let lsblk = format!(
        "{b}\\n{b}1 AZLINESP\\n{p} azlin-data0\\n",
        b = boot.display(),
        p = part.display()
    );
    let plan_boot = |lsblk: &str, rc: i32| {
        r.run_with(
            lsblk,
            rc,
            &format!(
                "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4; plan_boot_data; echo keep=$KEEP_BOOT_DATA",
                b = boot.display()
            ),
        )
    };
    // seen, and blkid says azlin-data0: kept
    r.xfs(&part, "azlin-data0");
    let (code, out, err) = plan_boot(&lsblk, 0);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("keep=1"), "{out}");
    // an lsblk that fails: not guessed
    let (code, _, err) = plan_boot(&lsblk, 1);
    assert_ne!(code, 0);
    assert!(err.contains("lsblk could not list"), "{err}");
    // listed but blank: formatted below, not kept
    let r2 = Rescue::new();
    let boot2 = r2.disk("boot", b"", b"");
    let blank = r2.disk("boot3", b"", b"");
    r2.blkid(&blank, 2, "");
    let lsblk2 = format!(
        "{b}\\n{p} azlin-data0\\n",
        b = boot2.display(),
        p = blank.display()
    );
    let (code, out, err) = r2.run(
        &lsblk2,
        &format!(
            "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4; plan_boot_data; echo keep=$KEEP_BOOT_DATA",
            b = boot2.display()
        ),
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("keep=0"), "{out}");
    // no partition 3 is listed, but an azlin XFS starts where it would: a damaged table over a
    // data partition, the image is not written over it
    let r3 = Rescue::new();
    let mut head = vec![0u8; 4 * 512];
    head.extend_from_slice(b"XFSB");
    head.resize(4 * 512 + 108, 0);
    head.extend_from_slice(b"azlin-data0\0");
    let boot3 = r3.disk("boot", &head, b"");
    let (code, _, err) = r3.run(
        &format!("{b}\\n{b}1 AZLINESP\\n", b = boot3.display()),
        &format!(
            "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4; plan_boot_data",
            b = boot3.display()
        ),
    );
    assert_ne!(code, 0);
    assert!(
        err.contains("azlin-data0") && err.contains("damaged table"),
        "{err}"
    );
    // no partition and zeros there: proceeds
    let r4 = Rescue::new();
    let boot4 = r4.disk("boot", b"", b"");
    let (code, out, err) = r4.run(
        &format!("{b}\\n{b}1 AZLINESP\\n", b = boot4.display()),
        &format!(
            "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4; plan_boot_data; echo keep=$KEEP_BOOT_DATA",
            b = boot4.display()
        ),
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("keep=0"), "{out}");
}

#[test]
fn the_metadata_ssd_is_kept_or_formatted_only_when_it_is_blank() {
    let r = Rescue::new();
    let ssd = r.disk("ssd", b"", b"");
    let meta = |ssd: &Path, keep: &str| {
        r.run(
            "",
            &format!(
                "KEEP_DATA={keep} META_DISK={d} plan_meta_disk; echo act=$META_ACT",
                d = ssd.display()
            ),
        )
    };
    // blank: formatted
    r.blkid(&ssd, 2, "");
    assert!(meta(&ssd, "1").1.contains("act=format"));
    // azlin-meta: kept on KEEP_DATA=1, formatted otherwise
    let kept = r.disk("kept", b"", b"");
    r.xfs(&kept, "azlin-meta");
    assert!(meta(&kept, "1").1.contains("act=keep"));
    assert!(meta(&kept, "0").1.contains("act=format"));
    // anything else stops the run
    let other = r.disk("other", b"", b"");
    r.xfs(&other, "azlin-data3");
    let (code, _, err) = meta(&other, "1");
    assert_ne!(code, 0);
    assert!(err.contains("META_DISK"), "{err}");
    let sick = r.disk("sick", b"", b"");
    r.blkid(&sick, 4, "");
    assert_ne!(meta(&sick, "1").0, 0, "blkid failed");
    // no metadata disk: none
    let (code, out, _) = r.run(
        "",
        "KEEP_DATA=1 META_DISK= plan_meta_disk; echo act=$META_ACT",
    );
    assert_eq!(code, 0);
    assert!(out.contains("act=none"), "{out}");
}

#[test]
fn the_boot_disk_must_not_be_an_azlin_data_disk() {
    let r = Rescue::new();
    let data = r.disk("data", b"", b"");
    r.xfs(&data, "azlin-data1");
    let guard = |disk: &Path, keep: &str| {
        r.run(
            "",
            &format!(
                "KEEP_DATA={keep} BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
                d = disk.display()
            ),
        )
    };
    let (code, _, err) = guard(&data, "1");
    assert_ne!(code, 0);
    assert!(err.contains("that is a data disk"), "{err}");
    // a fresh provision overwrites the boot disk by contract
    assert_eq!(guard(&data, "0").0, 0);
    // a boot disk with a partition table (what a node's boot disk is) passes
    let boot = r.disk("boot", b"", b"");
    r.blkid(&boot, 0, "PTTYPE=gpt");
    assert_eq!(guard(&boot, "1").0, 0);
}

#[test]
fn planning_writes_nothing() {
    let r = Rescue::new();
    let (kept, blank, boot, ssd) = (
        r.disk("kept", b"", b""),
        r.disk("blank", b"", b""),
        r.disk("boot", b"", b""),
        r.disk("ssd", b"", b""),
    );
    r.xfs(&kept, "azlin-data1");
    r.blkid(&blank, 2, "");
    r.blkid(&ssd, 2, "");
    let lsblk = format!("{b}\\n{b}1 AZLINESP\\n", b = boot.display());
    let (code, out, err) = r.run(
        &lsblk,
        &format!(
            "KEEP_DATA=1 BOOT_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4 META_DISK={s} TAKEN=azlin-data0; \
             guard_boot_disk; plan_boot_data; plan_data_disks {k} {bl}; plan_meta_disk; {PRINT}; echo meta=$META_ACT",
            b = boot.display(),
            s = ssd.display(),
            k = kept.display(),
            bl = blank.display(),
        ),
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("keep kept azlin-data1") && out.contains("format blank azlin-data2"),
        "{out}"
    );
    assert!(out.contains("meta=format"), "{out}");
    assert_eq!(r.writes(), "", "a plan called a tool that writes");
}

/// The script still parses, and still goes on when it is run as a file or piped to `bash -s`
/// (how azctl runs it) instead of sourced: only the sourcing returns at the guard.
#[test]
fn the_script_runs_on_when_it_is_not_sourced() {
    let script = super::build::iso_dir()
        .unwrap()
        .join("image")
        .join("provision-rescue.sh");
    let text = std::fs::read_to_string(&script).unwrap();
    let parsed = Command::new("bash")
        .arg("-n")
        .arg(&script)
        .status()
        .unwrap();
    assert!(parsed.success(), "bash -n");
    // without its required environment the file stops at BOOT_DISK, which is after the guard
    for how in ["file", "stdin"] {
        let mut cmd = Command::new("bash");
        cmd.env_remove("BOOT_DISK").env_remove("IMAGE_SHA256");
        let out = if how == "file" {
            cmd.arg(&script)
                .arg("img")
                .arg("node.toml")
                .output()
                .unwrap()
        } else {
            use std::io::Write;
            let mut child = cmd
                .args(["-s", "img", "node.toml"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
            child.wait_with_output().unwrap()
        };
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains("BOOT_DISK is required"),
            "{how}: the script did not go on to its own checks: {err}"
        );
    }
}

// ---- the script's own wall for disks that belong to a node (REVIEW28 C2-4 step C) ------------------

/// `guard_labelled` for `boot`, `data` and an optional metadata SSD, with `env` set first (the
/// run's KEEP_DATA and WIPE_LABELLED): (exit status, stdout, stderr).
fn wall(
    r: &Rescue,
    env: &str,
    boot: &Path,
    data: &[&Path],
    meta: Option<&Path>,
) -> (i32, String, String) {
    let list: Vec<String> = data.iter().map(|d| format!("'{}'", d.display())).collect();
    let meta = meta.map_or(String::new(), |m| format!("META_REAL='{}'; ", m.display()));
    r.run(
        "",
        &format!(
            "{env} BOOT_REAL='{}'; DATA_DISKS=({}); {meta}guard_labelled; echo passed",
            boot.display(),
            list.join(" ")
        ),
    )
}

/// The old script formatted whatever disks it was given: a mistyped server number reached another
/// node's disks. A data disk whose file system carries a node's label, the boot disk's ESP and
/// data partition, and the metadata SSD each stop the script, naming the disk and the labels, and
/// no tool that writes ran.
#[test]
fn a_disk_that_carries_a_nodes_label_stops_the_script_naming_it() {
    let r = Rescue::new();
    let clean = r.disk("clean", b"", b"");
    let data = r.disk("data", b"", b"");
    let boot = r.disk("boot", b"", b"");
    let ssd = r.disk("ssd", b"", b"");
    r.labels(&clean, 0, " \\next4 ");
    r.labels(&data, 0, "azlin-data1 ");
    r.labels(&boot, 0, " \\nAZLINESP AZLINESP\\n azlin-data0");
    r.labels(&ssd, 0, "azlin-meta ");
    // nothing on any of them: passes
    let (code, out, err) = wall(&r, "KEEP_DATA=0", &clean, &[&clean], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "passed");
    // a data disk
    let (code, _, err) = wall(&r, "KEEP_DATA=0", &clean, &[&clean, &data], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(&format!("{} (azlin-data1)", data.display())),
        "{err}"
    );
    assert!(
        !err.contains(&clean.display().to_string()),
        "only the labelled disk: {err}"
    );
    // the boot disk: both its labels
    let (code, _, err) = wall(&r, "KEEP_DATA=0", &boot, &[&clean], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(&format!("{} (AZLINESP,azlin-data0)", boot.display())),
        "{err}"
    );
    // the metadata SSD
    let (code, _, err) = wall(&r, "KEEP_DATA=0", &clean, &[&clean], Some(&ssd));
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(&format!("{} (azlin-meta)", ssd.display())),
        "{err}"
    );
    // every labelled disk is named at once, the operator sees all of them
    let (code, _, err) = wall(&r, "KEEP_DATA=0", &boot, &[&data], Some(&ssd));
    assert_eq!(code, 1, "{err}");
    for d in [&boot, &data, &ssd] {
        assert!(err.contains(&d.display().to_string()), "{err}");
    }
    assert!(err.contains("WIPE_LABELLED=1"), "the way on is said: {err}");
    assert_eq!(r.writes(), "", "the wall only reads");
}

/// The way past the wall is explicit and exact: `WIPE_LABELLED=1` (the server held a node that is
/// gone, or it is the node's own) and `KEEP_DATA=1` (the plans above keep the node's volumes);
/// `WIPE_LABELLED=0`, an empty value or any other word is no way past.
#[test]
fn the_wall_is_passed_by_wipe_labelled_or_keep_data_and_nothing_else() {
    let r = Rescue::new();
    let data = r.disk("data", b"", b"");
    let clean = r.disk("clean", b"", b"");
    r.labels(&data, 0, "azlin-data1 ");
    for (env, passes) in [
        ("KEEP_DATA=0", false),
        ("KEEP_DATA=0 WIPE_LABELLED=0", false),
        ("KEEP_DATA=0 WIPE_LABELLED=", false),
        ("KEEP_DATA=0 WIPE_LABELLED=yes", false),
        ("KEEP_DATA=0 WIPE_LABELLED=1", true),
        ("KEEP_DATA=1", true),
        ("KEEP_DATA=1 WIPE_LABELLED=0", true),
    ] {
        let (code, out, err) = wall(&r, &format!("{env};"), &clean, &[&data], None);
        assert_eq!(code == 0, passes, "{env}: {out}{err}");
    }
}

/// A failed read is not "no label": a disk `lsblk` cannot list stops the script, as `blkid` that
/// cannot read does (B7-3), and the message says which disk.
#[test]
fn a_disk_lsblk_cannot_list_is_not_taken_for_one_without_labels() {
    let r = Rescue::new();
    let clean = r.disk("clean", b"", b"");
    let sick = r.disk("sick", b"", b"");
    r.labels(&clean, 0, " ");
    r.labels(&sick, 32, "");
    let (code, _, err) = wall(&r, "KEEP_DATA=0", &clean, &[&sick], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("lsblk could not list") && err.contains(&sick.display().to_string()),
        "{err}"
    );
}

/// Only a node's labels count: a name that merely contains one (`azlin-data-backup`,
/// `my-azlin-data0`) is somebody else's label, and a script run with no data disk and no
/// metadata SSD (empty arrays under `set -u`) has nothing to ask about but the boot disk.
#[test]
fn only_a_nodes_own_labels_stop_the_script() {
    let r = Rescue::new();
    let other = r.disk("other", b"", b"");
    r.labels(
        &other,
        0,
        "azlin-data-backup x\\nmy-azlin-data0 \\nazlin-datax ",
    );
    let (code, out, err) = wall(&r, "KEEP_DATA=0", &other, &[], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "passed");
}

/// REVIEW28 X-DELTA-NODE-DATA-27: under KEEP_DATA=1 the boot disk is looked at, and a probe that
/// fails (blkid exited 4) is a refusal, no "nothing found": the image would go over a data disk
/// that is sick. A fresh provision (KEEP_DATA=0) overwrites the boot disk by contract and does not
/// look. On the old script the `error` state fell through the guard's `case`.
#[test]
fn x_delta_node_data_27_a_boot_disk_blkid_cannot_read_stops_a_run_that_keeps_data() {
    let r = Rescue::new();
    let sick = r.disk("sick", b"", b"");
    r.blkid(&sick, 4, "");
    let guard = |keep: &str| {
        r.run(
            "",
            &format!(
                "KEEP_DATA={keep} BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
                d = sick.display()
            ),
        )
    };
    let (code, _, err) = guard("1");
    assert_ne!(
        code, 0,
        "the image would be written over a disk nobody looked at"
    );
    assert!(
        err.contains("blkid exited 4") && err.contains("cannot be looked at"),
        "{err}"
    );
    assert_eq!(guard("0").0, 0, "a fresh provision overwrites by contract");
}

/// REVIEW28 X-DELTA-NODE-DATA-28 (the refusal): a GPT disk prints type none to blkid; the old
/// boot disk of a moved server holds a node's data in partition 3. The refusal names the partition
/// table and the node's labels it carries and says not to wipe it; a disk with a partition table and
/// no azlin label gets advice that says wipe only what is yours. On the old script both got
/// "type 'none', label ''" and "xfs_repair or wipefs -a it".
#[test]
fn x_delta_node_data_28_the_refusal_for_a_disk_with_a_partition_table_names_it_and_its_labels() {
    let r = Rescue::new();
    let old = r.disk("old", b"", b"");
    r.blkid(&old, 0, "PTTYPE=gpt");
    r.labels(&old, 0, "AZLINESP AZLINESP\\n azlin-data0");
    let (code, out, err) = plan(&r, "1", "", &[&old]);
    assert_ne!(code, 0, "{out}{err}");
    assert!(err.contains("partition table 'gpt'"), "{err}");
    assert!(
        err.contains("it carries azlin-data0") && err.contains("do not wipe it"),
        "{err}"
    );
    assert!(
        !err.contains("wipefs -a it"),
        "no advice to wipe a disk that holds a node's data: {err}"
    );
    assert!(
        !err.contains("AZLINESP"),
        "the ESP's label is no data: {err}"
    );
    // a partition table with nothing of a node's on it: look first, wipe only what is yours
    let plain = r.disk("plain", b"", b"");
    r.blkid(&plain, 0, "PTTYPE=gpt");
    r.labels(&plain, 0, "backup\\n");
    let (code, _, err) = plan(&r, "1", "", &[&plain]);
    assert_ne!(code, 0);
    assert!(
        err.contains("partition table 'gpt'") && err.contains("yours to erase"),
        "{err}"
    );
    // a disk lsblk cannot list is not guessed at
    let unlisted = r.disk("unlisted", b"", b"");
    r.blkid(&unlisted, 0, "PTTYPE=gpt");
    r.labels(&unlisted, 32, "");
    let (code, _, err) = plan(&r, "1", "", &[&unlisted]);
    assert_ne!(code, 0);
    assert!(err.contains("not guessing what it holds"), "{err}");
}

/// REVIEW28 X-DELTA-NODE-DATA-28 (the boot disk): KEEP_DATA=1 with BOOT_DATA=0 and an existing
/// azlin data partition on the boot disk - the image's partition table drops its entry and the XFS
/// is orphaned. The guard stops the run and says BOOT_DATA=1 keeps it; the ESP's own label is no
/// data; with BOOT_DATA=1 the data partition is `plan_boot_data`'s business.
#[test]
fn x_delta_node_data_28_keep_data_without_boot_data_stops_for_an_azlin_partition_on_the_boot_disk()
{
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    r.blkid(&boot, 0, "PTTYPE=gpt");
    r.labels(&boot, 0, "AZLINESP AZLINESP\\n azlin-data0");
    let guard = |boot_data: &str| {
        r.run(
            "",
            &format!(
                "KEEP_DATA=1 BOOT_DATA={boot_data} BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
                d = boot.display()
            ),
        )
    };
    let (code, _, err) = guard("0");
    assert_ne!(code, 0, "the data partition would be orphaned");
    assert!(
        err.contains("azlin-data0") && err.contains("BOOT_DATA=1") && err.contains("orphaned"),
        "{err}"
    );
    assert!(!err.contains("AZLINESP"), "{err}");
    assert_eq!(guard("1").0, 0, "BOOT_DATA=1: plan_boot_data decides");
    // an old image's boot disk: the ESP only
    let esp_only = r.disk("esp-only", b"", b"");
    r.blkid(&esp_only, 0, "PTTYPE=gpt");
    r.labels(&esp_only, 0, "AZLINESP AZLINESP\\n");
    let (code, _, err) = r.run(
        "",
        &format!(
            "KEEP_DATA=1 BOOT_DATA=0 BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
            d = esp_only.display()
        ),
    );
    assert_eq!(code, 0, "{err}");
    // a boot disk lsblk cannot list is not taken for one without data
    let unlisted = r.disk("unlisted", b"", b"");
    r.blkid(&unlisted, 0, "PTTYPE=gpt");
    r.labels(&unlisted, 32, "");
    let (code, _, err) = r.run(
        "",
        &format!(
            "KEEP_DATA=1 BOOT_DATA=0 BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
            d = unlisted.display()
        ),
    );
    assert_ne!(code, 0);
    assert!(err.contains("lsblk could not list"), "{err}");
    // a fresh provision overwrites the boot disk by contract
    let (code, _, _) = r.run(
        "",
        &format!(
            "KEEP_DATA=0 BOOT_DATA=0 BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
            d = boot.display()
        ),
    );
    assert_eq!(code, 0);
}

// ---- the wall against another node's disk (REVIEW28 X-AR4-24) --------------------------------------

/// `guard_foreign_serials` for `boot`, `data` and an optional metadata SSD under `foreign`
/// (FOREIGN_SERIALS), with `env` set first: (exit status, stdout, stderr).
fn serial_wall(
    r: &Rescue,
    env: &str,
    foreign: &str,
    boot: &Path,
    data: &[&Path],
    meta: Option<&Path>,
) -> (i32, String, String) {
    let list: Vec<String> = data.iter().map(|d| format!("'{}'", d.display())).collect();
    let meta = meta.map_or(String::new(), |m| format!("META_REAL='{}'; ", m.display()));
    r.run(
        "",
        &format!(
            "{env} FOREIGN_SERIALS='{foreign}'; BOOT_REAL='{}'; DATA_DISKS=({}); {meta}guard_foreign_serials; echo passed",
            boot.display(),
            list.join(" ")
        ),
    )
}

/// A disk whose serial another node reported stops the script, naming the disk, the serial and the
/// node - whatever case or padding `lsblk` writes the serial in, on the boot disk, a data disk and
/// the metadata SSD - and no tool that writes ran. The old script formatted every disk it was given.
#[test]
fn a_disk_another_node_reported_stops_the_script_naming_the_node() {
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    let data = r.disk("data", b"", b"");
    let mine = r.disk("mine", b"", b"");
    let ssd = r.disk("ssd", b"", b"");
    r.serial(&boot, 0, "MINE-0001");
    r.serial(&mine, 0, "MINE-0002");
    r.serial(&data, 0, "  WD-WCC4N0000002  ");
    r.serial(&ssd, 0, "S3-SERIAL-9999");
    let foreign = "n2|wd-wcc4n0000002 n3|s3-serial-9999";
    // only its own: passes
    let (code, out, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &boot, &[&mine], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "passed");
    // n2's disk as a data disk, n3's as the metadata SSD
    let (code, _, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &boot, &[&mine, &data], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains(&format!(
            "{} (serial wd-wcc4n0000002, node n2's)",
            data.display()
        )),
        "{err}"
    );
    assert!(!err.contains(&mine.display().to_string()), "{err}");
    let (code, _, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &boot, &[&mine], Some(&ssd));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("node n3's"), "{err}");
    // as the boot disk, with the data disk: both named at once
    let (code, _, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &data, &[&ssd], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("node n2's") && err.contains("node n3's"),
        "{err}"
    );
    assert_eq!(r.writes(), "", "the wall only reads");
}

/// Nothing passes it: not KEEP_DATA=1 (the node's own volumes are kept, another node's are not
/// its own), not WIPE_LABELLED=1 (a server that held a node that is gone), and a label that is
/// gone changes nothing - a serial is the disk.
#[test]
fn no_flag_passes_a_disk_another_node_reported() {
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    let data = r.disk("data", b"", b"");
    r.serial(&data, 0, "WD-WCC4N0000002");
    for env in [
        "KEEP_DATA=0",
        "KEEP_DATA=1",
        "KEEP_DATA=0 WIPE_LABELLED=1",
        "KEEP_DATA=1 WIPE_LABELLED=1",
    ] {
        let (code, _, err) = serial_wall(&r, env, "n2|WD-WCC4N0000002", &boot, &[&data], None);
        assert_eq!(code, 1, "{env}: {err}");
        assert!(err.contains("node n2's"), "{env}: {err}");
    }
}

/// A failed read is not "no serial": a disk `lsblk` cannot read the serial of stops the script
/// when there is a list to compare with. A disk with no serial, a serial under four characters
/// (a stand-in's "0"), an entry that only looks like a pattern and no list at all pass - and the
/// list's absence does not even ask `lsblk`.
#[test]
fn a_serial_that_cannot_be_read_stops_the_script_and_no_identity_passes() {
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    let sick = r.disk("sick", b"", b"");
    let blank = r.disk("blank", b"", b"");
    let tiny = r.disk("tiny", b"", b"");
    r.serial(&sick, 32, "");
    r.serial(&tiny, 0, "0");
    let foreign = "n2|0 n9|* n3|wd-wcc4n0000003";
    let (code, _, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &boot, &[&sick], None);
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("lsblk could not read the serial")
            && err.contains(&sick.display().to_string()),
        "{err}"
    );
    let (code, out, err) = serial_wall(&r, "KEEP_DATA=0", foreign, &boot, &[&blank, &tiny], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "passed");
    // no list: nothing is compared, so a disk lsblk cannot read is no obstacle
    let (code, out, err) = serial_wall(&r, "KEEP_DATA=0", "", &boot, &[&sick], None);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim(), "passed");
}

// ---- X-DELTA-OPS-CMD-34: residues of the rescue script ---------------------------------------------------

/// `bash -s` reads the script from stdin a byte at a time, and the header says no command reads it:
/// `apt-get` was handed the script's own stdin and could take the rest of the script for an answer.
/// The install gives both its calls none. A fake `apt-get` keeps whatever it reads from the stdin it
/// is given, and the test pipes the "rest of the script" into the shell that runs the install.
#[test]
fn x_delta_ops_cmd_34_the_install_gives_apt_get_no_stdin() {
    use std::io::Write;
    use std::process::Stdio;
    let r = Rescue::new();
    r.tool(
        "apt-get",
        "cat >> \"$FAKE_APT_STDIN\"\necho \"$*\" >> \"$FAKE_APT_CALLS\"\n",
    );
    let script = super::build::iso_dir()
        .unwrap()
        .join("image")
        .join("provision-rescue.sh");
    let seen = r.dir.path().join("apt-stdin");
    let calls = r.dir.path().join("apt-calls");
    let path = format!(
        "{}:{}",
        r.dir.path().join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new("bash")
        .arg("-c")
        .arg(format!(
            "set -euo pipefail; source '{}'; install_missing_tools",
            script.display()
        ))
        .env("PATH", path)
        .env("FAKE_APT_STDIN", &seen)
        .env("FAKE_APT_CALLS", &calls)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // the script reads nothing of it and may have ended before it is written: a closed pipe is no failure
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(b"THE REST OF THE SCRIPT\n");
    let o = child.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let called = std::fs::read_to_string(&calls).unwrap_or_default();
    assert!(
        called.contains("update") && called.contains("install"),
        "both calls ran: {called:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap_or_default(),
        "",
        "apt-get was given the script's stdin to read"
    );
}

/// Two names of one data disk (`/dev/sdb` and its `/dev/disk/by-id/...` link) are one disk: it was
/// compared against the boot disk and the metadata SSD by what `readlink -f` resolves to, never
/// against another data disk, so it was formatted twice under two labels, and the second format
/// destroys what the first made. `azctl`'s own check is textual: it cannot see the link.
#[test]
fn x_delta_ops_cmd_34_two_names_of_one_data_disk_are_refused() {
    let r = Rescue::new();
    let sdb = r.disk("sdb", b"", b"");
    let sdc = r.disk("sdc", b"", b"");
    let link = r.dir.path().join("by-id-ata-DISK-B");
    std::os::unix::fs::symlink(&sdb, &link).unwrap();
    let (code, _, err) = r.run(
        "",
        &format!(
            "guard_distinct_disks {} {} {}",
            sdb.display(),
            sdc.display(),
            link.display()
        ),
    );
    assert_ne!(code, 0, "{err}");
    assert!(
        err.contains("by-id-ata-DISK-B") && err.contains("same disk"),
        "{err}"
    );
    // distinct disks pass, and so does no disk at all
    let (code, _, err) = r.run(
        "",
        &format!("guard_distinct_disks {} {}", sdb.display(), sdc.display()),
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(r.run("", "guard_distinct_disks").0, 0);
}

/// The script's hints name what exists. The boot-disk guard said "(azctl --boot-data)" and azctl
/// has `--no-boot-disk-data` (BOOT_DATA=1 is its default): the hint names that flag, and a pair
/// check finds it on `node provision`. The refusal of a boot disk whose table was cut between the
/// image and the partition (`plan_boot_data`) names the command that makes the partition again, in
/// the script's own labels.
#[test]
fn x_delta_ops_cmd_34_the_hints_name_flags_azctl_has_and_a_way_out() {
    use clap::CommandFactory;
    let cli = crate::ctl::Cli::command();
    let provision = cli
        .find_subcommand("node")
        .and_then(|n| n.find_subcommand("provision"))
        .expect("node provision");
    assert!(
        provision
            .get_arguments()
            .any(|a| a.get_id().as_str() == "no_boot_disk_data"),
        "the flag the hint names"
    );
    assert!(
        provision
            .get_arguments()
            .all(|a| a.get_id().as_str() != "boot_data"),
        "and no flag of the old hint's name"
    );
    // the boot-disk guard
    let r = Rescue::new();
    let boot = r.disk("boot", b"", b"");
    r.blkid(&boot, 0, "PTTYPE=gpt");
    r.labels(&boot, 0, "AZLINESP AZLINESP\\n azlin-data0");
    let (code, _, err) = r.run(
        "",
        &format!(
            "KEEP_DATA=1 BOOT_DATA=0 BOOT_DISK={d} BOOT_REAL={d} guard_boot_disk",
            d = boot.display()
        ),
    );
    assert_ne!(code, 0);
    assert!(
        err.contains("--no-boot-disk-data") && !err.contains("--boot-data"),
        "{err}"
    );
    // the cut table
    let r3 = Rescue::new();
    let mut head = vec![0u8; 4 * 512];
    head.extend_from_slice(b"XFSB");
    head.resize(4 * 512 + 108, 0);
    head.extend_from_slice(b"azlin-data0\0");
    let boot3 = r3.disk("boot", &head, b"");
    let (code, _, err) = r3.run(
        &format!("{b}\\n{b}1 AZLINESP\\n", b = boot3.display()),
        &format!(
            "KEEP_DATA=1 BOOT_DISK={b} BOOT_REAL={b} DATA_START=4; plan_boot_data",
            b = boot3.display()
        ),
    );
    assert_ne!(code, 0);
    assert!(
        err.contains("sgdisk -n 3:4:0")
            && err.contains("-c 3:azlin-data0")
            && err.contains("run again"),
        "the way out is named: {err}"
    );
}
