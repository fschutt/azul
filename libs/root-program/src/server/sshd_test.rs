use super::*;

#[test]
fn only_a_key_that_is_enough_and_no_password_counts_as_key_only() {
    let says = |password: &str, asks: &str, keys: &str, methods: &str| {
        judged(&format!("port 22\npubkeyauthentication {keys}\npasswordauthentication {password}\nkbdinteractiveauthentication {asks}\nauthenticationmethods {methods}\nhostbasedauthentication no\n"))
    };
    assert_eq!(says("no", "no", "yes", "any"), Ok(SignIn::KeyOnly));
    assert_eq!(says("no", "no", "yes", "publickey,password publickey"), Ok(SignIn::KeyOnly));
    assert_eq!(says("yes", "no", "yes", "any"), Ok(SignIn::Password));
    assert_eq!(says("no", "yes", "yes", "any"), Ok(SignIn::Password));
    assert_eq!(says("no", "no", "no", "any"), Err(SshdNo::NoKeys));
    assert_eq!(says("no", "no", "yes", "publickey,password"), Err(SshdNo::NoKeys));
    assert_eq!(judged("port 22\n"), Err(SshdNo::Broken));
    assert_eq!(judged(""), Err(SshdNo::Broken));
}

#[test]
fn the_ports_are_the_ones_of_the_addresses() {
    let two = "port 22\naddressfamily any\nlistenaddress [::]:22\nlistenaddress 0.0.0.0:22\nlistenaddress 192.0.2.7:2200 rdomain mgmt\nusepam yes\n";
    assert_eq!(listens_at(two), Ok(BTreeSet::from([22, 2200])));
    for bad in ["", "port 22\n", "listenaddress 0.0.0.0\n", "listenaddress 0.0.0.0:ssh\n", "listenaddress 0.0.0.0:22\nlistenaddress \n"] {
        assert_eq!(listens_at(bad), Err(SshdNo::Broken), "{bad}");
    }
}

#[test]
fn the_accounts_with_a_password_are_found() {
    let shadow = "root:$y$j9T$a$b:19000:0:99999:7:::\ndaemon:*:1::::::\nlocked:!$6$a:1::::::\nnone::1::::::\nold:abJnggxhB/yWI:1::::::\n";
    assert_eq!(with_password(shadow), Ok(vec!["root", "old"]));
    for bad in ["root\n", "a,host=b:$6$a:1\n", "a b:$6$a:1\n", ":$6$a:1\n"] {
        assert_eq!(with_password(bad), Err(SshdNo::Accounts), "{bad}");
    }
}

#[test]
fn the_folder_of_the_addition_has_to_be_read() {
    assert!(reads_additions("# x\nInclude /etc/ssh/sshd_config.d/*.conf\n"));
    assert!(reads_additions("  include \"/etc/ssh/sshd_config.d/*.conf\"\n"));
    assert!(!reads_additions("#Include /etc/ssh/sshd_config.d/*.conf\nIncludes /etc/ssh/sshd_config.d/*.conf\nInclude /etc/other/*.conf\n"));
    assert!(!reads_additions("Match Address 192.0.2.0/24\n  PasswordAuthentication yes\nInclude /etc/ssh/sshd_config.d/*.conf\n"));
    assert!(reads_additions("Include /etc/ssh/sshd_config.d/*.conf\nmatch user bob\n  X11Forwarding no\n"));
}
