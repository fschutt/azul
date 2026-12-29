use super::*;
use crate::help::Folder;

const DEBIAN: &str = "NAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nID=debian\n";
const UBUNTU: &str = "ID=ubuntu\nVERSION_ID=\"24.04\"\n";

fn debian(number: &str) -> String {
    format!("Linux version 6.12.122+deb13-amd64 (x@y) (gcc-14 (Debian 14.2.0-19) 14.2.0) #1 SMP PREEMPT_DYNAMIC Debian {number} (2026-12-15)")
}

fn at(release: &str, version: &str) -> Stands {
    let folder = Folder::new();
    folder.write("etc/os-release", release);
    folder.write("proc/version", version);
    kernel(&folder.0, &folder.0.join("proc"))
}

#[test]
fn a_kernel_is_good_from_the_lowest_version_of_its_own_line() {
    assert_eq!(at(DEBIAN, &debian("6.12.122-1")), Stands::Good);
    assert_eq!(at(DEBIAN, &debian("6.12.130-1")), Stands::Good);
    assert!(matches!(at(DEBIAN, &debian("6.12.121-1")), Stands::Bad { is, .. } if is == "6.12.121-1"));
    let ubuntu = |number: &str| at(UBUNTU, &format!("Linux version {number}-generic (b@l) (gcc-13 13.3.0) #1-Ubuntu SMP"));
    assert_eq!(ubuntu("6.8.0-163"), Stands::Good);
    assert!(matches!(ubuntu("6.8.0-155"), Stands::Bad { .. }));
    assert_eq!(ubuntu("7.0.0-44"), Stands::Good);
    assert!(matches!(ubuntu("6.17.0-99"), Stands::Bad { wanted, .. } if wanted.contains("no mends")));
}

#[test]
fn what_nobody_wrote_down_is_not_known_and_never_good() {
    assert!(matches!(at("ID=arch\nVERSION_ID=1\n", &debian("6.12.122-1")), Stands::NotKnown { .. }));
    assert!(matches!(at(DEBIAN, &debian("6.20.1-1")), Stands::NotKnown { .. }), "another line of kernels");
    assert!(matches!(at(DEBIAN, "Linux"), Stands::NotKnown { .. }));
    let empty = Folder::new();
    let found = check(&empty.0, &empty.0.join("proc"), Updates::NotSaid);
    assert_eq!(found.len(), 3 + MODULES.len() + SETTINGS.len());
    assert!(found.iter().all(|one| matches!(one.stands, Stands::NotKnown { .. })), "{found:?}");
}

#[test]
fn a_restart_is_due_when_a_newer_kernel_lies_there_or_a_package_asks() {
    let folder = Folder::new();
    let proc = folder.0.join("proc");
    folder.write("proc/sys/kernel/osrelease", "6.12.121+deb13-amd64\n");
    folder.write("boot/vmlinuz-6.12.121+deb13-amd64", "");
    assert_eq!(restart(&folder.0, &proc), Stands::Good);
    folder.write("boot/vmlinuz-6.12.122+deb13-amd64", "");
    assert!(matches!(restart(&folder.0, &proc), Stands::Bad { is, .. } if is.contains("6.12.122")));
    folder.write("proc/sys/kernel/osrelease", "6.12.122+deb13-amd64\n");
    assert_eq!(restart(&folder.0, &proc), Stands::Good);
    folder.write("run/reboot-required", "");
    assert!(matches!(restart(&folder.0, &proc), Stands::Bad { .. }));
}

#[test]
fn a_module_is_good_only_when_it_cannot_be_loaded() {
    let folder = Folder::new();
    folder.write("proc/modules", "esp4 28672 0 - Live 0x0\nsctp_diag 1 0 - Live 0x0\n");
    folder.write("etc/modprobe.d/x.conf", "blacklist rxrpc\ninstall sctp /bin/false\ninstall esp4 /bin/false\n");
    folder.write("etc/modprobe.d/x.conf.bak", "install vsock /bin/false\n");
    let found = modules(&folder.0, &folder.0.join("proc"));
    let of = |name: &str| found.iter().find(|one| one.topic == Topic::Module(name.to_string())).map(|one| one.stands.clone()).unwrap();
    assert_eq!(of("sctp"), Stands::Good);
    assert!(matches!(of("esp4"), Stands::Bad { is, .. } if is == "loaded"), "blocked after it was loaded");
    assert!(matches!(of("rxrpc"), Stands::Bad { .. }), "a blacklist does not stop a load by name");
    assert!(matches!(of("vsock"), Stands::Bad { .. }), "not a file that is read");
}

#[test]
fn a_setting_and_the_updates_are_compared() {
    let folder = Folder::new();
    folder.write("proc/sys/kernel/kptr_restrict", "0\n");
    folder.write("proc/sys/kernel/dmesg_restrict", "1\n");
    let proc = folder.0.join("proc");
    assert_eq!(setting(&proc, "kernel/kptr_restrict", 1), Stands::Bad { is: "0".to_string(), wanted: "1".to_string() });
    assert_eq!(setting(&proc, "kernel/dmesg_restrict", 1), Stands::Good);
    assert_eq!((waiting(Updates::Waiting(0)), matches!(waiting(Updates::Waiting(2)), Stands::Bad { .. })), (Stands::Good, true));
}
