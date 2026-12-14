use super::*;

const FINGERPRINT: &str = "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8";

fn full() -> ServerEntry {
    ServerEntry {
        name: "pages".to_string(),
        login: "root@pages.example.org".to_string(),
        ssh_port: 2222,
        host_key: Some(FINGERPRINT.to_string()),
        key: Some(KeyRef::Store("azlin-workspace-ssh-main-3f9a".to_string())),
        written_by: Some("AzWorkspace 0.1.0".to_string()),
    }
}

fn bare() -> ServerEntry {
    ServerEntry { name: "plain".to_string(), login: "me@10.0.0.7".to_string(), ssh_port: 22, host_key: None, key: None, written_by: None }
}

#[test]
fn an_entry_is_written_in_the_documented_shape_and_reads_back_as_itself() {
    assert_eq!(
        full().to_text(),
        "azproxy-server 1\nwritten-by AzWorkspace 0.1.0\nlogin root@pages.example.org\nssh-port 2222\nhost-key SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8\nkey store azlin-workspace-ssh-main-3f9a\n"
    );
    assert_eq!(ServerEntry::parse("pages", &full().to_text()).unwrap(), full());
    assert_eq!(bare().to_text(), "azproxy-server 1\nlogin me@10.0.0.7\nssh-port 22\n");
    assert_eq!(ServerEntry::parse("plain", &bare().to_text()).unwrap(), bare());
    let mut with_file = full();
    with_file.key = Some(KeyRef::File(PathBuf::from("/home/me/.ssh/id ed25519")));
    assert!(with_file.to_text().ends_with("key file /home/me/.ssh/id ed25519\n"));
    assert_eq!(ServerEntry::parse("pages", &with_file.to_text()).unwrap(), with_file);
}

#[test]
fn a_file_that_is_not_exactly_this_shape_is_refused_with_the_name_of_the_server() {
    let ok = full().to_text();
    let cases = [
        ("a header of another version", ok.replace("azproxy-server 1", "azproxy-server 2"), "file-version"),
        ("a header of another kind", ok.replace("azproxy-server 1", "azproxy-proxy 1"), "file-kind"),
        ("a login that is none", ok.replace("root@pages.example.org", "pages.example.org"), "server-bad"),
        ("a port of 0", ok.replace("ssh-port 2222", "ssh-port 0"), "server-bad"),
        ("a port over 65535", ok.replace("ssh-port 2222", "ssh-port 70000"), "server-bad"),
        ("a fingerprint of md5", ok.replace(FINGERPRINT, "MD5:aa:bb:cc"), "server-bad"),
        ("a fingerprint that is too short", ok.replace(FINGERPRINT, "SHA256:abc"), "server-bad"),
        ("a key of another kind", ok.replace("key store azlin-workspace-ssh-main-3f9a", "key agent main"), "server-bad"),
        ("a key store name that is none", ok.replace("azlin-workspace-ssh-main-3f9a", "../x"), "server-bad"),
        ("a key file with no path", ok.replace("key store azlin-workspace-ssh-main-3f9a", "key file "), "server-bad"),
        ("a line it does not know", format!("{ok}note hello\n"), "file-line"),
        ("lines out of order", ok.replace("login root@pages.example.org\nssh-port 2222\n", "ssh-port 2222\nlogin root@pages.example.org\n"), "file-line"),
        ("no login", "azproxy-server 1\n".to_string(), "file-line"),
    ];
    for (what, text, code) in cases {
        let failure = ServerEntry::parse("pages", &text).unwrap_err();
        assert_eq!(failure.code, code, "{what}: {failure:?}");
        assert_eq!(failure.exit, azdrive_cli::tools::exit::CONFIG, "{what}");
    }
    let failure = ServerEntry::parse("pages", &ok.replace("ssh-port 2222", "ssh-port 0")).unwrap_err();
    assert!(failure.message.contains("\"pages\"") && failure.message.contains("ssh-port"), "{}", failure.message);
}

#[test]
fn a_key_reference_is_the_path_a_record_and_an_ssh_target_carry() {
    let store = KeyRef::Store("azlin-workspace-ssh-main-3f9a".to_string());
    assert_eq!(store.path(), PathBuf::from("store:azlin-workspace-ssh-main-3f9a"));
    assert_eq!(sshkey::store_name(&store.path()), Some("azlin-workspace-ssh-main-3f9a"));
    let file = KeyRef::File(PathBuf::from("/home/me/.ssh/id_ed25519"));
    assert_eq!(file.path(), PathBuf::from("/home/me/.ssh/id_ed25519"));
    assert_eq!(sshkey::store_name(&file.path()), None);
}

#[test]
fn an_entry_that_would_not_read_back_is_refused_before_it_is_written() {
    assert!(full().check().is_ok() && bare().check().is_ok());
    let mut name = full();
    name.name = "a/b".to_string();
    assert!(name.check().unwrap_err().message.contains("cannot name a server"));
    let mut long = full();
    long.written_by = Some("x".repeat(200));
    assert!(long.check().unwrap_err().message.contains("does not read back"));
    let mut empty = full();
    empty.written_by = Some(String::new());
    assert!(empty.check().is_err());
    let mut lines = full();
    lines.key = Some(KeyRef::File(PathBuf::from("/a\nb")));
    assert!(lines.check().is_err());
    let mut port = full();
    port.ssh_port = 0;
    assert!(port.check().is_err());
    let mut login = full();
    login.login = "nobody".to_string();
    assert!(login.check().is_err());
    let mut print = full();
    print.host_key = Some("SHA256:short".to_string());
    assert!(print.check().is_err());
}

#[test]
fn a_fingerprint_is_sha256_and_the_base64_of_32_bytes() {
    assert!(valid_fingerprint(FINGERPRINT));
    for bad in ["", "SHA256:", "sha256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8", "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8=", "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY", "SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8 x"] {
        assert!(!valid_fingerprint(bad), "{bad:?}");
    }
}
