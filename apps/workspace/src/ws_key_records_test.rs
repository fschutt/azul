use azproxy::{
    home::ProxyRecord,
    servers::{KeyRef, ServerEntry},
};
use azul_storage::testing::TempDir;

use super::*;

fn record(name: &str, nr: u8, key: PathBuf) -> ProxyRecord {
    ProxyRecord {
        name: name.to_string(),
        login: format!("{name}@203.0.113.7"),
        ssh_port: 22,
        key,
        bind: "127.0.0.1".to_string(),
        port: 8080,
        bridge_public: vec![nr; 32],
        link: azproxy::serverlist::LinkId::parse(&format!("{nr:02x}").repeat(48)).expect("96 digits"),
        version: "v".to_string(),
        object: None,
        drive: None,
        publisher: None,
        instance: None,
        peer_port: None,
        mode: azproxy::unit::Mode::System,
    }
}

/// A key may be the only way into a server, whichever list names it. A list that cannot be read is told, and hides no key of the others.
#[test]
fn every_list_that_names_a_key_is_read_and_a_damaged_one_is_told() {
    let dir = TempDir::new("key-records");
    let records = Records { azproxy: Some(dir.path().join("azproxy")), azci: Some(dir.path().join("azci")) };
    assert_eq!(records.named(), Named::default(), "neither program was ever used here");

    let home = Home::new(dir.path().join("azproxy"));
    home.save_record(&record("pages", 1, sshkey::store_key("azlin-workspace-ssh-pages-1"))).expect("saved");
    home.save_record(&record("gone", 2, sshkey::store_key("azlin-workspace-ssh-gone-1"))).expect("saved");
    home.retire_record("gone", 5).expect("taken out");
    home.save_record(&record("other", 4, sshkey::store_key("key-of-another-program"))).expect("saved");
    home.save_record(&record("file", 3, dir.path().join("id_ed25519"))).expect("saved");
    let server = ServerEntry { name: "mail".to_string(), login: "root@203.0.113.8".to_string(), ssh_port: 22, host_key: None, key: Some(KeyRef::Store("azlin-workspace-ssh-mail-1".to_string())), written_by: None };
    home.save_server(&server).expect("saved");
    let nodes = dir.path().join("azci/nodes");
    std::fs::create_dir_all(&nodes).expect("a folder");
    std::fs::write(nodes.join("vm"), "login=me@10.0.0.2\nport=22\nkey=store:azlin-workspace-ssh-vm-1\n").expect("written");
    std::fs::write(nodes.join("broken"), "login=\n").expect("written");

    let named = records.named();
    let keys: Vec<&str> = named.keys.iter().map(String::as_str).collect();
    assert_eq!(keys, ["azlin-workspace-ssh-gone-1", "azlin-workspace-ssh-mail-1", "azlin-workspace-ssh-pages-1", "azlin-workspace-ssh-vm-1"]);
    assert_eq!(named.unread, ["nodes/broken: damaged"]);

    let with = |name: &str| records.that_sign_in(&|key| key == sshkey::store_key(name));
    assert_eq!((with("azlin-workspace-ssh-pages-1"), with("azlin-workspace-ssh-vm-1")), (vec!["pages".to_string()], vec!["vm".to_string()]));
    // a website that was taken out needs its key no more, and the app itself asks for the servers
    assert_eq!((with("azlin-workspace-ssh-gone-1"), with("azlin-workspace-ssh-mail-1")), (Vec::new(), Vec::new()));
}
