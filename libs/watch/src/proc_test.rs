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
    assert_eq!(proc.ids().into_iter().collect::<Vec<_>>(), vec![12]);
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
    let names: Vec<String> = Proc(folder.0.clone()).ports(32_768).iter().map(|port| port.item().name).collect();
    assert_eq!(names, ["tcp 127.0.0.1:8080", "tcp 0.0.0.0:40001", "tcp [::1]:80", "udp 0.0.0.0:53"]);
}

#[test]
fn a_sign_in_counts_only_below_the_ssh_service_of_root() {
    let process = |account, name: &str, words: &str| Process { id: 9, parent: 8, account, name: name.into(), words: words.into() };
    let user = process(1_000, "sshd-session", "sshd-session: felix@notty");
    assert_eq!(signed_in(&user, Some(&process(0, "sshd-session", ""))), Some("felix".to_string()));
    assert_eq!(signed_in(&user, Some(&process(1_000, "sshd-session", ""))), None);
    assert_eq!(signed_in(&user, Some(&process(0, "bash", ""))), None);
    assert_eq!(signed_in(&user, None), None);
    assert_eq!(signed_in(&process(0, "sshd-session", "sshd-session: felix [priv]"), Some(&process(0, "sshd", ""))), None);
}
