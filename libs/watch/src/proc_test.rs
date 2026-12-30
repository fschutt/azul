use super::*;
use crate::help::Folder;

const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

fn stat(folder: &Folder, id: u32, name: &str, parent: u32, words: &str) {
    folder.write(&format!("{id}/stat"), format!("{id} ({name}) S {parent} 1 1 0"));
    folder.write(&format!("{id}/cmdline"), words.replace(' ', "\0"));
}

#[test]
fn a_name_with_brackets_does_not_move_the_parent() {
    assert_eq!(parse_stat("7 (a) S 1 (b) S 42 7"), Some(("a) S 1 (b".to_string(), 42)));
    assert_eq!(parse_stat("7 (a"), None);
    assert_eq!(parse_stat(")("), None);
}

#[test]
fn a_process_is_read() {
    let folder = Folder::new();
    stat(&folder, 12, "azci", 1, "/usr/bin/azci __serve");
    let proc = Proc(folder.0.clone());
    assert_eq!(proc.ids(&|_| None).both().0.into_keys().collect::<Vec<_>>(), vec![12]);
    let process = proc.process(12).unwrap();
    assert_eq!((process.name.as_str(), process.parent, process.words.as_str()), ("azci", 1, "/usr/bin/azci __serve"));
    assert!(!process.line().contains("__serve"), "the words may hold a secret");
    assert_eq!(proc.process(13), None);
}

#[cfg(target_endian = "little")]
#[test]
fn listening_ports_are_read_and_connections_are_not() {
    let folder = Folder::new();
    let listen = "   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 555 1\n";
    let chosen_by_the_kernel = "   2: 0100007F:9C40 00000000:0000 0A 0:0 0:0 0 1000 0 560 1\n   3: 00000000:9C41 00000000:0000 0A 0:0 0:0 0 1000 0 561 1\n";
    let connected = "   1: 0100007F:1F91 0100007F:1F92 01 00000000:00000000 00:00000000 00000000  1000        0 556 1\n";
    folder.write("net/tcp", format!("{HEAD}{listen}{chosen_by_the_kernel}{connected}"));
    folder.write("net/tcp6", format!("{HEAD}   0: 00000000000000000000000001000000:0050 00000000000000000000000000000000:0000 0A 0:0 0:0 0 0 0 557 1\n"));
    folder.write("net/udp", format!("{HEAD}   0: 00000000:0035 00000000:0000 07 0:0 0:0 0 0 0 558 1\n   1: 00000000:C350 00000000:0000 07 0:0 0:0 0 0 0 559 1\n"));
    let (ports, left) = Proc(folder.0.clone()).ports(32_768).both();
    let names: Vec<(&str, u32)> = ports.iter().map(|(item, port)| (item.name.as_str(), port.account)).collect();
    assert_eq!(names, [("tcp 0.0.0.0:40001", 1_000), ("tcp 127.0.0.1:8080", 1_000), ("tcp [::1]:80", 0), ("udp 0.0.0.0:53", 0)]);
    assert!(left.is_empty());
}

#[cfg(target_endian = "little")]
#[test]
fn an_account_with_too_many_ports_hides_none_of_root() {
    let folder = Folder::new();
    // the ports of the account stand first in the table of the kernel
    let of_account: String = (1_000..1_600).map(|port| format!("   0: 00000000:{port:04X} 00000000:0000 0A 0:0 0:0 0 1001 0 {port} 1\n")).collect();
    folder.write("net/tcp", format!("{HEAD}{of_account}   0: 00000000:115C 00000000:0000 0A 0:0 0:0 0 0 0 7 1\n"));
    let (ports, left) = Proc(folder.0.clone()).ports(32_768).both();
    assert_eq!(ports.len(), 513);
    assert_eq!(ports.get(&Item::new(Kind::Port, "tcp 0.0.0.0:4444")).map(|port| port.account), Some(0));
    assert_eq!(left, crate::share::Left::from([(Whose::Account { number: 1_001 }, 88)]));
}

#[test]
fn an_account_with_too_many_processes_hides_none_of_root() {
    let folder = Folder::new();
    let most = u32::try_from(PROCESSES.account).unwrap();
    (1..=most + 2).for_each(|id| fs::create_dir(folder.0.join(id.to_string())).unwrap());
    let of_account = |id: u32| Some(if id > most { 0 } else { 1_001 });
    assert!(proc_ids(&folder, &of_account).1.is_empty());
    let of_account = |id: u32| Some(if id > most + 1 { 0 } else { 1_001 });
    let (ids, left) = proc_ids(&folder, &of_account);
    assert!(ids.contains_key(&(most + 2)) && !ids.contains_key(&(most + 1)));
    assert_eq!(left, crate::share::Left::from([(Whose::Account { number: 1_001 }, 1)]));
}

fn proc_ids(folder: &Folder, account: &dyn Fn(u32) -> Option<u32>) -> (BTreeMap<u32, ()>, crate::share::Left) {
    Proc(folder.0.clone()).ids(account).both()
}

#[cfg(target_endian = "little")]
#[test]
fn a_connection_is_found_behind_the_rows_of_all_the_visitors() {
    let folder = Folder::new();
    // 40 000 connections that came in at port 443, and one that the account 1000 made to 203.0.113.5:443
    let row = |local: &str, account: u32, socket: u64| format!("   1: 0100000A:{local} 057100CB:01BB 01 00000000:00000000 00:00000000 00000000  {account}        0 {socket} 1\n");
    let visitors: String = (0..40_000).map(|socket| row("01BB", 0, socket)).collect();
    folder.write("net/tcp", format!("{HEAD}{visitors}{}{}", row("9C41", 1_000, 50_000), row("9C42", 33, 50_001)));
    let (open, left) = Proc(folder.0.clone()).connections(1_000, &BTreeSet::from([443])).both();
    assert_eq!(open.values().map(|row| (row.address.as_str(), row.port, row.socket)).collect::<Vec<_>>(), [("203.0.113.5", 443, 50_000)]);
    assert!(left.is_empty());
}

#[test]
fn a_sign_in_counts_only_below_the_ssh_service_of_root() {
    let folder = Folder::new();
    let process = |account, name: &str, words: &str| Process { id: 9, parent: 8, account, name: name.into(), words: words.into() };
    let door = |process: &Process, parent: Option<&Process>| Proc(folder.0.join("proc")).door(&folder.0, process, parent);
    let felix = Door::In { user: "felix".to_string(), from: Origin::NotKnown };
    let user = process(1_000, "sshd-session", "sshd-session: felix@notty");
    assert_eq!(door(&user, Some(&process(0, "sshd-session", ""))), felix);
    assert_eq!(door(&user, Some(&process(1_000, "sshd-session", ""))), Door::Other);
    assert_eq!(door(&user, Some(&process(0, "bash", ""))), Door::Other);
    assert_eq!(door(&user, None), Door::Other);
}

/// What `/proc` said on 29 December 2026 on Ubuntu 24.04 (OpenSSH 9.6, one program for all) and on Debian 13 (OpenSSH 10.0, `sshd-session` for each
/// connection). Only the name of the account is another one. The end of the words is filled up with zeros.
#[test]
fn the_processes_of_ssh_on_real_servers_say_who_is_in() {
    let listener = "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups";
    let felix = Door::In { user: "felix".to_string(), from: Origin::NotKnown };
    let ubuntu = [(906, 1, 0, "sshd", listener, Door::Other), (31, 906, 0, "sshd", "sshd: felix [priv]", Door::NotYet), (32, 31, 1_000, "sshd", "sshd: felix@notty", felix.clone())];
    let debian = [(913, 1, 0, "sshd", listener, Door::Other), (41, 913, 0, "sshd-session", "sshd-session: felix [priv]", Door::NotYet), (42, 41, 1_000, "sshd-session", "sshd-session: felix", felix.clone())];
    // the socket of Debian 13 that takes connections from the server itself, `sshd-unix-local.socket`: one sshd for each
    let for_one = [
        (51, 1, 0, "sshd-session", "sshd-session: [accepted]", Door::NotYet),
        (52, 51, 0, "sshd", "", Door::Other),
        (61, 1, 0, "sshd-session", "sshd-session: felix [priv]", Door::Other),
        (62, 61, 1_000, "sshd-session", "sshd-session: felix@notty", felix),
    ];
    let folder = Folder::new();
    for (id, group) in [(51, "/system.slice/system-sshd.slice/sshd@2-3450203-1000.service"), (52, "/system.slice/system-sshd.slice/sshd@2-3450203-1000.service"), (61, "/user.slice/user-1000.slice/session-14808.scope")] {
        folder.write(&format!("{id}/cgroup"), format!("0::{group}\n"));
    }
    let proc = Proc(folder.0.clone());
    for (id, parent, account, name, words, says) in ubuntu.into_iter().chain(debian).chain(for_one) {
        folder.write(&format!("{id}/account"), account.to_string());
        folder.write(&format!("{id}/stat"), format!("{id} ({name}) S {parent} 1"));
        folder.write(&format!("{id}/cmdline"), format!("{words}\0\0\0\0\0\0\0\0"));
        let process = proc.process(id).unwrap();
        assert_eq!(proc.door(&folder.0, &process, proc.process(parent).as_ref()), says, "{words:?}");
    }
}

#[test]
fn root_signs_in_where_systemd_starts_one_ssh_service_for_each_connection() {
    let folder = Folder::new();
    let door = |account, parent, words: &str| {
        let process = Process { id: 9, parent, account, name: "sshd-session".into(), words: words.into() };
        let of_parent = Process { id: parent, parent: 0, account: 0, name: "systemd".into(), words: "/sbin/init".into() };
        Proc(folder.0.join("proc")).door(&folder.0, &process, Some(&of_parent))
    };
    let root = |from: Origin| Door::In { user: "root".to_string(), from };
    // the words of OpenSSH up to 9.7. Later ones start a second process, and its parent is called sshd-session
    let (asks, is_in) = ("sshd: [accepted]", "sshd: root@pts/0");
    for unit in ["system-sshd.slice/sshd@2-3450203-1000.service", "system-ssh.slice/ssh@7-10.0.0.1:22-203.0.113.5:50122.service", "sshd-vsock@1.service"] {
        folder.write("proc/9/cgroup", format!("0::/system.slice/{unit}\n"));
        assert_eq!((door(0, 1, asks), door(0, 1, "sshd: root [priv]"), door(0, 1, is_in)), (Door::NotYet, Door::NotYet, root(Origin::NotKnown)), "{unit}");
        assert_eq!(door(0, 1, "sshd: root"), root(Origin::NotKnown), "ssh -N on a server where ssh opens no session");
        assert_eq!((door(1_000, 1, is_in), door(0, 7, is_in)), (Door::Other, Door::Other), "another account, and another parent");
    }
    // `passwd`, started by somebody who chose these words: a process of root, and no sign-in
    for group in [
        "/system.slice/azproxy.service/ssh@1.service",
        "/system.slice/azproxy.service",
        "/system.slice/system-postgresql.slice/postgresql@17-main.service",
        "/user.slice/user-1000.slice/user@1000.service/app.slice/sshd@1.service",
        "/user.slice/user-1000.slice/session-c12.scope",
    ] {
        folder.write("proc/9/cgroup", format!("0::{group}\n"));
        assert_eq!((door(0, 1, asks), door(0, 1, is_in)), (Door::Other, Door::Other), "{group}");
    }

    // behind the sign-in it is in the session of root, a moment before systemd has written down who opened it
    folder.write("proc/9/cgroup", "0::/user.slice/user-0.slice/session-c12.scope\n");
    assert_eq!((door(0, 1, "sshd: root [priv]"), door(0, 1, "sshd: root"), door(0, 1, is_in)), (Door::NotYet, Door::NotYet, Door::NotYet));
    folder.write("run/systemd/sessions/c12", "UID=0\nUSER=root\nREMOTE_HOST=203.0.113.5\nLEADER=9\n");
    let elsewhere = Origin::Address { address: "203.0.113.5".to_string() };
    assert_eq!((door(0, 1, "sshd: root [priv]"), door(0, 1, "sshd: root"), door(0, 1, is_in)), (Door::NotYet, root(elsewhere.clone()), root(elsewhere)));
    // root is in through another process, and started `su postgres`. Whoever has that account starts `passwd` with these words and ends the one between
    folder.write("run/systemd/sessions/c12", "UID=0\nUSER=root\nREMOTE_HOST=203.0.113.5\nLEADER=7\n");
    assert_eq!((door(0, 1, asks), door(0, 1, "sshd: root"), door(0, 1, is_in)), (Door::Other, Door::Other, Door::Other));
}

#[test]
fn what_a_sign_in_of_root_starts_is_no_second_sign_in() {
    let folder = Folder::new();
    let process = |id, parent, name: &str, words: &str| Process { id, parent, account: 0, name: name.into(), words: words.into() };
    let door = |process: &Process, parent: &Process| Proc(folder.0.join("proc")).door(&folder.0, process, Some(parent));
    let root = Door::In { user: "root".to_string(), from: Origin::NotKnown };
    let listener = process(8, 1, "sshd", "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups");
    // OpenSSH up to 9.7: one process, and below it the one that becomes the shell. It has the words of the one above it until it runs its own program
    for words in ["sshd: root@pts/0", "sshd: root"] {
        let first = process(9, 8, "sshd", words);
        assert_eq!((door(&first, &listener), door(&process(10, 9, "sshd", words), &first)), (root.clone(), Door::NotYet), "{words}");
        assert_eq!(door(&process(10, 9, "bash", "-bash"), &first), Door::Other);
    }
    // since 9.8 two of them
    let opens = process(9, 8, "sshd-session", "sshd-session: root [priv]");
    let second = process(10, 9, "sshd-session", "sshd-session: root@pts/0");
    assert_eq!((door(&opens, &listener), door(&second, &opens), door(&process(11, 10, "sshd-session", "sshd-session: root@pts/0"), &second)), (Door::NotYet, root, Door::NotYet));
}

#[test]
fn a_service_that_waits_for_connections_is_no_sign_in_whatever_its_settings_say() {
    let folder = Folder::new();
    let process = |id, parent, words: &str| Process { id, parent, account: 0, name: "sshd".into(), words: words.into() };
    let words = "sshd: /usr/sbin/sshd -D -o AllowUsers=felix@203.0.113.5 [listener] 0 of 10-100 startups";
    let listener = process(8, 1, words);
    // for a moment, the process of a new connection has the words of the service. Then it becomes the sign-in, so it is asked again
    assert_eq!(Proc(folder.0.join("proc")).door(&folder.0, &process(9, 8, words), Some(&listener)), Door::NotYet);
}

#[test]
fn the_service_of_a_process_is_read_from_its_control_group() {
    let is = |groups: &str| {
        let folder = Folder::new();
        folder.write("9/cgroup", groups);
        Proc(folder.0.clone()).unit(9)
    };
    let service = Some("/system.slice/azrun.service".to_string());
    assert_eq!(is("0::/system.slice/azrun.service\n"), service);
    assert_eq!(is("0::/system.slice/azrun.service/runner\n"), service);
    assert_eq!(is("0::/system.slice/azrun.service/evil.service/x.scope\n"), service, "a service can make groups with any name below its own");
    assert_eq!(is("12:pids:/user.slice\n1:name=systemd:/system.slice/azrun.service\n0::/\n"), service, "an older system");
    let of_user = "/user.slice/user-1000.slice/user@1000.service/app.slice/azproxy.service";
    assert_eq!(is(&format!("0::{of_user}\n")), Some(of_user.to_string()));
    for none in ["0::/user.slice/user-1000.slice/session-3.scope\n", "0::/user.slice/user-1000.slice/user@1000.service/init.scope\n", "0::/init.scope\n", "0::/\n", "", "x"] {
        assert_eq!(is(none), None, "{none:?}");
    }
}

#[test]
fn a_connection_without_a_terminal_is_a_sign_in_and_one_that_only_asks_is_none() {
    let folder = Folder::new();
    let service = Process { id: 8, parent: 1, account: 0, name: "sshd".into(), words: "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups".into() };
    let door = |account, words: &str| {
        let process = Process { id: 9, parent: 8, account, name: "sshd-session".into(), words: words.into() };
        Proc(folder.0.join("proc")).door(&folder.0, &process, Some(&service))
    };
    let is_in = |user: &str, from: &Origin| Door::In { user: user.to_string(), from: from.clone() };
    let elsewhere = Origin::Address { address: "203.0.113.5".to_string() };
    // ssh -N
    assert_eq!(door(1_000, "sshd-session: felix"), is_in("felix", &Origin::NotKnown));
    for asks in ["sshd-session: [accepted]", "sshd-session: felix [priv]", "sshd-session: root [priv]", "sshd-session: felix@corp [priv]"] {
        assert_eq!(door(0, asks), Door::NotYet, "{asks}");
    }
    assert_eq!((door(990, "sshd: felix [net]"), door(1_000, "sshd-session: felix [priv]")), (Door::NotYet, Door::NotYet));

    // root is in, also without a terminal. Up to OpenSSH 9.7 the first process says so itself
    assert_eq!(door(0, "sshd: root"), is_in("root", &Origin::NotKnown), "a server without systemd, or an ssh that opens no session");
    folder.write("proc/9/cgroup", "0::/user.slice/user-0.slice/session-c12.scope\n");
    folder.write("run/systemd/sessions/c12", "UID=0\nUSER=root\nREMOTE_HOST=203.0.113.5\nLEADER=9\n");
    assert_eq!((door(0, "sshd: root [priv]"), door(0, "sshd: root"), door(0, "sshd: root@pts/0")), (Door::NotYet, is_in("root", &elsewhere), is_in("root", &elsewhere)));
    // since 9.8 a second one does, below the one that opened the session
    folder.write("run/systemd/sessions/c12", "UID=0\nUSER=root\nREMOTE_HOST=203.0.113.5\nLEADER=8\n");
    assert_eq!((door(0, "sshd-session: root"), door(0, "sshd-session: root@pts/0")), (is_in("root", &elsewhere), is_in("root", &elsewhere)));
    folder.write("run/systemd/sessions/c12", "UID=1000\nUSER=felix\nREMOTE_HOST=203.0.113.5\nLEADER=9\n");
    assert_eq!(door(0, "sshd-session: felix [priv]"), Door::Other, "the process of the account tells it");
    folder.write("run/systemd/sessions/c12", "UID=1000\nUSER=felix\nREMOTE_HOST=203.0.113.5\nLEADER=8\n");
    assert_eq!(door(1_000, "sshd-session: felix@pts/0"), is_in("felix", &elsewhere), "its parent opened the session");
    folder.write("run/systemd/sessions/c12", "UID=1000\nUSER=felix\nREMOTE_HOST=a b\nLEADER=8\n");
    assert_eq!(door(1_000, "sshd-session: felix@pts/0"), is_in("felix", &Origin::NotKnown), "no address has a space");
    folder.write("run/systemd/sessions/c12", "UID=0\nUSER=root\nLEADER=7\n");
    assert_eq!(door(0, "sshd-session: root [priv]"), Door::NotYet, "the session of another process");
}
