use super::*;

#[test]
fn a_file_has_one_package_or_none() {
    assert_eq!(owner_in("openssh-server: /usr/sbin/sshd\n", "/usr/sbin/sshd"), Some("openssh-server".to_string()));
    assert_eq!(owner_in("libc6:amd64: /lib/x\n", "/lib/x"), Some("libc6:amd64".to_string()));
    for text in ["a, b: /x\n", "diversion by dash from: /x\n", "--root=y: /x\n", ": /x\n", "a: /xy\n", ""] {
        assert_eq!(owner_in(text, "/x"), None, "{text}");
    }
}

#[test]
fn a_changed_file_is_named() {
    let text = "??5?????? c /etc/ssh/sshd_config\n??5??????   /usr/bin/x\n";
    assert!(names(text, "/usr/bin/x") && names(text, "/etc/ssh/sshd_config"));
    assert!(!names(text, "/bin/x"));
}
