//! The kernel's own crash, kept for the next boot (ENTERPRISE27 M42). A kernel panic, an oops
//! (`panic_on_oops`) or a machine the watchdog reset left nothing behind: the log ring is a tmpfs
//! and the console is gone. With `CONFIG_PSTORE` and its EFI variables backend
//! (`kernel/common.config`), the kernel writes the end of its log into the firmware's variable
//! store as it dies. At the next boot init mounts pstore, writes each record into its log (which
//! logship takes to Turso) and removes it, so the firmware's few kilobytes are free for the next.

use std::path::{Path, PathBuf};

use rustix::mount::MountFlags;

use crate::util::safe_fs;

/// Where the kernel's pstore file system goes.
pub const MOUNT: &str = "/sys/fs/pstore";
/// The most of one record that goes into the log (the kernel keeps a few kB per record).
pub const RECORD_MAX: u64 = 32 * 1024;
/// The most records one boot reports and removes; the rest wait for the next boot.
pub const RECORDS_MAX: usize = 16;

/// One record the kernel left: its file name (`dmesg-efi-<id>`), its text (at most
/// [`RECORD_MAX`] bytes) and its path, removed once it is in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub text: String,
    pub path: PathBuf,
}

/// Whether the kernel has the pstore file system (`/proc/filesystems`, `nodev\tpstore`).
pub fn supported(filesystems: &str) -> bool {
    filesystems
        .lines()
        .any(|l| l.split_whitespace().last() == Some("pstore"))
}

/// The records in `dir` in their names' order (the kernel numbers them), at most
/// [`RECORDS_MAX`]; what is no regular file is left out.
pub fn records(dir: &Path) -> Vec<Record> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            use std::io::Read;
            // a regular file only, its first RECORD_MAX bytes: a longer record is cut, not lost
            let mut bytes = Vec::new();
            safe_fs::open_regular(&path)
                .ok()?
                .take(RECORD_MAX)
                .read_to_end(&mut bytes)
                .ok()?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let name = path.file_name()?.to_str()?.to_string();
            Some(Record { name, text, path })
        })
        .take(RECORDS_MAX)
        .collect()
}

/// What a crash record says happened, for the server's screen: `Kernel panic - not syncing: Attempted to
/// kill init!` out of `<0>[   12.345678] Kernel panic - not syncing: ...`. None when no line of it has one
/// of the kernel's words for a crash: the kernel cuts a long log into several records.
fn reason(text: &str) -> Option<&str> {
    const WORDS: [&str; 5] = [
        "Kernel panic",
        "BUG:",
        "Oops",
        "Unable to handle",
        "watchdog:",
    ];
    text.lines()
        .find_map(|l| {
            WORDS
                .iter()
                .find_map(|w| l.find(w).and_then(|at| l.get(at..)))
        })
        .map(str::trim)
}

/// At boot: mount pstore when the kernel has it, say each record of the last crash in the log,
/// then remove it. A kernel without pstore (an older image) says nothing.
pub fn harvest() {
    let filesystems = std::fs::read_to_string("/proc/filesystems").unwrap_or_default();
    if !supported(&filesystems) {
        return;
    }
    let mounted = std::fs::read_to_string("/proc/self/mounts").ok();
    let there = mounted
        .as_deref()
        .is_some_and(|m| super::parse::mounts_lists(m, MOUNT, Some("pstore")));
    if !there {
        let flags = MountFlags::NOSUID
            .union(MountFlags::NOEXEC)
            .union(MountFlags::NODEV);
        if let Err(e) = super::sys::mount("pstore", MOUNT, "pstore", flags, "") {
            crate::initwarn!("pstore at {MOUNT}: {e}; a kernel crash before this boot is not read");
            return;
        }
    }
    let records = records(Path::new(MOUNT));
    if !records.is_empty() {
        let why = records.iter().rev().find_map(|r| reason(&r.text));
        super::status::note_fault(&format!(
            "the kernel of this server crashed before this start: {}",
            why.unwrap_or("the end of its log is in this server's log")
        ));
    }
    for r in records {
        crate::initwarn!(
            "the kernel crashed before this boot; its last words ({}): {}",
            r.name,
            r.text.trim()
        );
        if let Err(e) = std::fs::remove_file(&r.path) {
            crate::initwarn!(
                "{}: {e}; it is said again at the next boot",
                r.path.display()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ENTERPRISE27 M42: a kernel's crash left nothing for the next boot. The kernel's pstore
    /// records are found in their order, cut to their limit, and only regular files count.
    #[test]
    fn m42_the_kernels_crash_records_are_read_in_order_and_bounded() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("dmesg-efi-2"),
            "Kernel panic - not syncing: two",
        )
        .unwrap();
        std::fs::write(dir.path().join("dmesg-efi-1"), "Oops: one").unwrap();
        std::fs::create_dir(dir.path().join("a-dir")).unwrap();
        let long = "x".repeat(RECORD_MAX as usize * 2);
        std::fs::write(dir.path().join("dmesg-efi-3"), &long).unwrap();
        let got = records(dir.path());
        let names: Vec<&str> = got.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["dmesg-efi-1", "dmesg-efi-2", "dmesg-efi-3"]);
        assert_eq!(got[1].text, "Kernel panic - not syncing: two");
        assert!(got[2].text.len() as u64 <= RECORD_MAX, "cut to its limit");
        assert!(!got[2].text.is_empty());
        for i in 0..RECORDS_MAX + 4 {
            std::fs::write(dir.path().join(format!("dmesg-efi-z{i:02}")), "more").unwrap();
        }
        assert_eq!(
            records(dir.path()).len(),
            RECORDS_MAX,
            "a boot reports a bounded number"
        );
        assert!(records(&dir.path().join("none")).is_empty());
    }

    /// The screen has room for one sentence: the line with the kernel's word for the crash, without the
    /// level and the time in front of it.
    #[test]
    fn the_screen_gets_the_line_that_says_what_happened() {
        let record = "Panic#1 Part1\n<6>[    9.100000] eth0: up\n<0>[   12.345678] Kernel panic - not syncing: Attempted to kill init!\n<0>[   12.4] CPU: 0\n";
        assert_eq!(
            reason(record),
            Some("Kernel panic - not syncing: Attempted to kill init!")
        );
        assert_eq!(
            reason("Panic#1 Part2\n<6>[    1.0] Linux version 7.2\n"),
            None
        );
        assert_eq!(reason(""), None);
    }

    #[test]
    fn m42_pstore_is_mounted_only_where_the_kernel_has_it() {
        let with = "nodev\tsysfs\nnodev\ttmpfs\nnodev\tpstore\n\txfs\n";
        assert!(supported(with));
        assert!(!supported("nodev\tsysfs\n\txfs\n"));
        assert!(!supported("nodev\tpstorefs\n"));
    }
}
