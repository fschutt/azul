use azlin_syscalls::Who;

use super::*;
use crate::{
    may::{Around, Files, Limits, Memory, User},
    variables::Variables,
};

fn may(files: Files, net: Net) -> May {
    May { around: Around::TheMachine, files, hidden: Vec::new(), net, calls: Who::Engine, user: User::Shared, limits: Limits { open: 64, file: 1 << 20, memory: Memory::HeldByTheCaller }, variables: Variables::none() }
}

fn files(system: System) -> Files {
    Files { run: vec!["/tools".into()], read: vec!["/app".into()], write: vec!["/data".into()], sockets: vec!["/run/door".into()], system, own_process: OwnProcess::Closed }
}

/// The rights of one path. 0: no rule names it.
fn of(plan: &Plan, wanted: &str) -> u64 {
    plan.rules.iter().map(|rule| match rule { Rule::Below { path, rights, .. } if path == Path::new(wanted) => *rights, Rule::Below { .. } | Rule::Port { .. } => 0 }).fold(0, |all, rights| all | rights)
}

fn ports(plan: &Plan) -> Vec<(u16, u64)> {
    plan.rules.iter().filter_map(|rule| match rule { Rule::Port { port, rights } => Some((*port, *rights)), Rule::Below { .. } => None }).collect()
}

/// What azrun and the engine of azci give a folder that is written, in their own copies of these rules (December 2026).
const WRITE_BEFORE: u64 = 0b1111 & !1 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15;

#[test]
fn no_version_opens_more_than_the_copies_before() {
    for version in 1..=12 {
        let before = |rights: u64| rights & known(version.min(8));
        let plan = Plan::of(Path::new("/engine"), &may(files(System::Libraries), Net::Closed), version);
        assert_eq!(of(&plan, "/engine"), before(RUN), "{version}");
        assert_eq!(of(&plan, "/app"), before(READ), "{version}");
        // stricter by name: the calls of a device are open for the four devices only
        assert_eq!(of(&plan, "/data"), before(WRITE_BEFORE) & !DEVICE, "{version}");
        assert_eq!(of(&plan, "/dev/null") & !before(WRITE_BEFORE), 0, "{version}");
        // stricter by name: the keys beside the certificates are closed
        assert_eq!(of(&plan, "/etc/ssl"), 0, "{version}");
        assert_eq!(of(&plan, "/etc/ssl/certs"), before(READ), "{version}");
        assert_eq!(of(&plan, "/proc"), 0, "{version}");
    }
}

/// The whole list: a path that somebody adds shows here.
#[test]
fn a_program_with_the_libraries_gets_these_paths_and_no_others() {
    let mut files = files(System::Libraries);
    (files.run, files.read, files.write, files.sockets) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let plan = Plan::of(Path::new("/engine"), &may(files, Net::Closed), 12);
    let below = |rights: u64| plan.rules.iter().filter_map(|rule| match rule { Rule::Below { path, rights: has, .. } if *has == rights => path.to_str(), _ => None }).collect::<Vec<_>>();
    assert_eq!(below(RUN), ["/engine", "/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"]);
    let read = [
        "/lib", "/lib64", "/usr/lib", "/usr/lib64", "/etc/ld.so.cache", "/etc/localtime", "/etc/hosts", "/etc/resolv.conf", "/etc/nsswitch.conf", "/etc/ssl/certs", "/usr/share/zoneinfo",
        "/proc/cpuinfo", "/proc/meminfo", "/proc/stat", "/proc/sys/vm/overcommit_memory", "/sys/devices/system/cpu",
    ];
    assert_eq!(below(READ), read);
    assert_eq!(below(OF_A_DEVICE), ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"]);
    assert_eq!(plan.rules.len(), 5 + read.len() + 4);
}

#[test]
fn a_version_is_asked_only_what_it_knows() {
    for version in 1..=12 {
        let net = Net::Only { listen: vec![80], connect: vec![443], datagrams: vec![53] };
        let plan = Plan::of(Path::new("/engine"), &may(files(System::Programs), net), version);
        for rule in &plan.rules {
            let (rights, handled) = match rule {
                Rule::Below { rights, .. } => (*rights, plan.files),
                Rule::Port { rights, .. } => (*rights, plan.ports),
            };
            assert!(rights != 0 && rights & !handled == 0, "{version}: {rule:?}");
        }
        assert_eq!(plan.ports == 0, version < 4, "{version}");
        assert_eq!(plan.outside == 0, version < 6, "{version}");
        // the struct is long enough for what is asked
        assert!(length(version) >= if plan.outside != 0 { 24 } else if plan.ports != 0 { 16 } else { 8 }, "{version}");
        assert_eq!(of(&plan, "/run/door"), if version < 9 { 0 } else { SOCKET }, "{version}");
    }
}

#[test]
fn ports_are_open_one_by_one() {
    let net = Net::Only { listen: vec![8080], connect: vec![5432], datagrams: vec![53] };
    let plan = |net: &Net, version| ports(&Plan::of(Path::new("/engine"), &may(files(System::Nothing), net.clone()), version));
    assert_eq!(plan(&net, 3), []);
    assert_eq!(plan(&net, 9), [(8080, LISTEN), (5432, CONNECT)]);
    assert_eq!(plan(&net, 10), [(8080, LISTEN), (5432, CONNECT), (53, SEND_UDP), (0, LISTEN_UDP)]);
    assert_eq!(plan(&Net::Closed, 12), []);
    let closed = Plan::of(Path::new("/engine"), &may(files(System::Nothing), Net::Closed), 12);
    assert_eq!(closed.ports, 0b1111);
    let in_a_box = Plan::of(Path::new("/engine"), &may(files(System::Nothing), Net::OfItsBox), 12);
    assert_eq!(in_a_box.ports, 0);
}

#[test]
fn a_program_without_the_system_gets_only_what_is_named() {
    let plan = Plan::of(Path::new("/engine"), &may(files(System::Nothing), Net::Closed), 12);
    assert_eq!(plan.rules.len(), 5);
    assert!(plan.rules.iter().all(|rule| matches!(rule, Rule::Below { missing: Missing::IsAFault, .. })));
}

#[test]
fn nothing_that_is_written_can_be_started() {
    assert_eq!(WRITE & EXECUTE, 0);
    assert_eq!(WRITE & (1 << 6 | 1 << 11), 0, "devices");
}
