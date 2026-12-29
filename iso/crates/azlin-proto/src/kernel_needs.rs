//! What the node's userland needs of the kernel (RF32, class K29). The image's kernel options are
//! derived from fragments (`iso/kernel/*.config`) over `allnoconfig`, so an option that nothing
//! in the fragments names is simply not there, and nothing says so: init's `net.ipv4.tcp_syncookies`
//! write failed with "no such file" on a kernel built without `CONFIG_SYN_COOKIES` and the only
//! trace was a console line (REVIEW28 B7-13).
//!
//! [`NEEDS`] turns it around: each row is an option and the program of ours that stops working
//! without it. The fragments must hold every row (`the_fragments_hold_every_need`), a built
//! `.config` must (`azctl`'s `check_config` calls [`missing`]), and every sysctl init writes must
//! name its option here (`every_sysctl_init_writes_has_its_option`).
//!
//! A row is added WITH its consumer: an entry read from nothing fails a build for no reason. The
//! first rows to arrive with their fixes: `EFIVAR_FS` (init reads the boot entry through
//! efivarfs, WO-11; a row since init does) and the options of the sysctls B7-13 found.

/// What needs the option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consumer {
    /// A sysctl init writes: the key, or a family ending in `.` (`net.ipv4.`).
    Sysctl(&'static str),
    /// A system call a program of the image makes.
    Syscall(&'static str),
    /// A file system the image mounts.
    Mount(&'static str),
    /// A device node or a `/proc` or `/sys` file a program reads or writes.
    Device(&'static str),
    /// A netlink family init or s3d talks.
    Netlink(&'static str),
    /// A tool the image carries.
    Binary(&'static str),
}

impl Consumer {
    /// The consumer in a sentence, for a failure that names it.
    #[must_use]
    pub const fn text(&self) -> &'static str {
        match *self {
            Consumer::Sysctl(s)
            | Consumer::Syscall(s)
            | Consumer::Mount(s)
            | Consumer::Device(s)
            | Consumer::Netlink(s)
            | Consumer::Binary(s) => s,
        }
    }
}

/// One option the userland needs, and who needs it.
#[derive(Debug, Clone, Copy)]
pub struct Need {
    /// The option without `CONFIG_`.
    pub option: &'static str,
    /// `true`: it must be on (`=y`); `false`: it must stay off (attack surface nothing uses).
    pub want: bool,
    pub consumer: Consumer,
    pub why: &'static str,
}

const fn on(option: &'static str, consumer: Consumer, why: &'static str) -> Need {
    Need {
        option,
        want: true,
        consumer,
        why,
    }
}

/// The options the image's programs need. Every row's consumer is a program of ours that exists.
pub const NEEDS: &[Need] = &[
    // init writes /proc/sys/<key> (init/mod.rs SYSCTLS, s3d/memory/kernel.rs vm_settings)
    on("SYSCTL", Consumer::Sysctl("kernel."), "kernel.panic, kernel.panic_on_oops and the printk keys"),
    on("SYSCTL", Consumer::Sysctl("fs."), "fs.file-max and the protected symlinks and hardlinks"),
    on("PROC_SYSCTL", Consumer::Device("/proc/sys"), "init's sysctl writes go through /proc/sys"),
    on("PRINTK", Consumer::Sysctl("kernel.printk"), "the console level; the key does not exist without the option"),
    on("NET", Consumer::Sysctl("net.core."), "the socket buffer limits"),
    on("INET", Consumer::Sysctl("net.ipv4."), "tcp buffers, the unprivileged port start, rp_filter, redirects"),
    on("IPV6", Consumer::Sysctl("net.ipv6."), "accept_ra and accept_redirects are switched off"),
    on("SYN_COOKIES", Consumer::Sysctl("net.ipv4.tcp_syncookies"), "a SYN flood on the public S3 port; the key does not exist without the option (B7-13)"),
    on("TCP_CONG_BBR", Consumer::Sysctl("net.ipv4.tcp_congestion_control"), "init selects bbr"),
    on("NET_SCH_FQ", Consumer::Sysctl("net.core.default_qdisc"), "init selects fq, which BBR wants"),
    // the node firewall and the vSwitch talk netlink (init/firewall.rs, init/vlan.rs): no userspace tool
    on("NETFILTER", Consumer::Netlink("netfilter (init/firewall.rs)"), "the node's own ruleset"),
    on("NETFILTER_NETLINK", Consumer::Netlink("nfnetlink (init/firewall.rs)"), "the ruleset is sent over nfnetlink"),
    on("NF_TABLES", Consumer::Netlink("nf_tables (init/firewall.rs)"), "the ruleset's tables and chains"),
    on("NF_TABLES_INET", Consumer::Netlink("nf_tables inet family (init/firewall.rs)"), "one table for IPv4 and IPv6"),
    on("NF_CONNTRACK", Consumer::Netlink("conntrack (init/firewall.rs)"), "`ct state established` in the ruleset"),
    on("NFT_CT", Consumer::Netlink("nft ct expression (init/firewall.rs)"), "`ct state` matches"),
    on("VLAN_8021Q", Consumer::Netlink("rtnetlink vlan link (init/vlan.rs)"), "the vSwitch's 802.1Q link"),
    // file systems
    on("XFS_FS", Consumer::Mount("xfs on the data disks and the metadata SSD (init/disks.rs)"), "the data disks"),
    on("VFAT_FS", Consumer::Mount("vfat on the ESP (init/config.rs, init/upgrade.rs)"), "node.toml and the slots"),
    on("PSTORE", Consumer::Mount("pstore (init/pstore.rs)"), "the kernel's own crash, read into the log at the next boot"),
    on("EFI_VARS_PSTORE", Consumer::Mount("pstore in the firmware's variable store (init/pstore.rs)"), "where the crash is kept"),
    on("EFIVAR_FS", Consumer::Mount("efivarfs (init/config.rs: the ESP the firmware booted)"), "BootCurrent and the boot entry name the booted partition when several volumes are labelled AZLINESP (WO-11)"),
    // system calls and devices
    on("FILE_LOCKING", Consumer::Syscall("fcntl record locks: SQLite locks raft.db and meta.db"), "without them every s3d start ends in \"database is locked\""),
    on("SECCOMP", Consumer::Syscall("seccomp (libs/syscalls, init/locks.rs)"), "s3d and logship keep the system calls on their list only; without it they do not start"),
    on("SECURITY", Consumer::Syscall("landlock_restrict_self (libs/syscalls, init/locks.rs)"), "Landlock is a security module"),
    on("SECURITY_LANDLOCK", Consumer::Syscall("landlock_restrict_self (libs/syscalls, init/locks.rs)"), "s3d and logship keep the folders and ports they name only; without it they do not start"),
    on("EPOLL", Consumer::Syscall("epoll_wait (tokio)"), "the runtime polls with epoll"),
    on("EVENTFD", Consumer::Syscall("eventfd2 (tokio)"), "the runtime wakes with eventfd"),
    on("FUTEX", Consumer::Syscall("futex (every thread)"), "locks and parking"),
    on("MEMBARRIER", Consumer::Binary("mkfs.xfs (userspace RCU, init/format.rs)"), "the static mkfs.xfs calls membarrier"),
    on("KEXEC_FILE", Consumer::Syscall("kexec_file_load (init/upgrade.rs)"), "a release is a kexec into the new slot"),
    on("PSI", Consumer::Device("/proc/pressure/memory (s3d/memory/pressure.rs)"), "s3d's memory-pressure guard"),
    on("WATCHDOG", Consumer::Device("/dev/watchdog (init/watchdog.rs)"), "init feeds the hardware watchdog"),
    on("WATCHDOG_CORE", Consumer::Device("/dev/watchdog (init/watchdog.rs)"), "the watchdog device node"),
    // interfaces nothing calls stay out
    Need {
        option: "IO_URING",
        want: false,
        consumer: Consumer::Syscall("io_uring_setup: nothing of ours calls it"),
        why: "attack surface with no caller (tokio polls with epoll)",
    },
    Need {
        option: "PACKET",
        want: false,
        consumer: Consumer::Syscall("socket(AF_PACKET): nothing of ours opens one"),
        why: "DHCP uses a UDP socket bound to the interface; AF_PACKET has a history of local privilege escalations",
    },
    Need {
        option: "MODULES",
        want: false,
        consumer: Consumer::Binary("no modprobe in the image"),
        why: "everything the image needs is built in",
    },
];

/// Sysctl keys init writes that exist in every kernel the image can be, each with the reason.
/// A key that is not here and not named by a [`Consumer::Sysctl`] row fails
/// `every_sysctl_init_writes_has_its_option`. Empty: every key has an option today.
pub const SYSCTLS_WITHOUT_OPTION: &[(&str, &str)] = &[];

/// Whether `key` is covered by a sysctl consumer: the key itself, or a family ending in `.`.
#[must_use]
pub fn sysctl_has_option(key: &str) -> bool {
    NEEDS.iter().any(|n| match n.consumer {
        Consumer::Sysctl(c) => key == c || (c.ends_with('.') && key.starts_with(c)),
        _ => false,
    }) || SYSCTLS_WITHOUT_OPTION.iter().any(|(k, _)| *k == key)
}

/// The value of `CONFIG_<option>` in a kernel config text (a fragment or a built `.config`): the
/// last line that sets it, `# CONFIG_X is not set` as `n`; none when the text never mentions it.
#[must_use]
pub fn value_of<'a>(config: &'a str, option: &str) -> Option<&'a str> {
    let name = format!("CONFIG_{option}");
    let mut found = None;
    for line in config.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(name.as_str()) {
            if let Some(v) = rest.strip_prefix('=') {
                found = Some(v.trim());
            }
        } else if line == format!("# {name} is not set") {
            found = Some("n");
        }
    }
    found
}

/// The needs a kernel config (a built `.config`, or a fragment merge) does not meet: a wanted
/// option that is not `y`, an unwanted one that is.
#[must_use]
pub fn missing(config: &str) -> Vec<&'static Need> {
    NEEDS
        .iter()
        .filter(|n| {
            let v = value_of(config, n.option);
            if n.want {
                v != Some("y")
            } else {
                v == Some("y")
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/kernel_needs_tests.rs"]
mod tests;
