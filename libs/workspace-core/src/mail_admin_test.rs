//! Passwords go to the mail server and to nobody else, whoever listens on its port, reads its temporary files or chose a display name.

use serde_json::json;

use super::*;

#[test]
fn only_a_field_for_a_secret_gets_the_password() {
    let member = json!({"description": PASSWORD_PLACEHOLDER, "credentials": {"0": {"@type": "Password", "secret": PASSWORD_PLACEHOLDER}}});
    let Place::Once { text, mark } = place_of_password(&[member]) else { panic!("one place") };
    assert_eq!(text.matches(&mark).count(), 1, "{text}");
    let set: Value = serde_json::from_str(&text.replace(&mark, "new")).unwrap();
    assert_eq!(set, json!({"description": PASSWORD_PLACEHOLDER, "credentials": {"0": {"@type": "Password", "secret": "new"}}}));
    // the mark is another one than every text of the member
    let member = json!({"description": "@@PASSWORD@@ @@PASSWORD-1@@", "credentials/1/secret": PASSWORD_PLACEHOLDER});
    let Place::Once { text, mark } = place_of_password(&[member]) else { panic!("one place") };
    assert_eq!((mark.as_str(), text.matches(&mark).count()), ("@@PASSWORD-2@@", 1));
    assert_eq!(place_of_password(&[json!({"description": PASSWORD_PLACEHOLDER, "secret": "typed"})]), Place::Nowhere);
}

#[test]
fn two_places_belong_to_nobody() {
    let one = json!({"secret": PASSWORD_PLACEHOLDER});
    assert_eq!(place_of_password(&[one.clone(), one.clone()]), Place::Several);
    assert_eq!(place_of_password(&[json!({"a": one, "b": [one]})]), Place::Several);
}

#[test]
fn a_password_with_a_quote_stays_one_value_for_curl() {
    assert_eq!(curl_login("anna@example.org", "a\"b\\c\nd"), "user = \"anna@example.org:a\\\"b\\\\c\\nd\"");
}

#[test]
fn the_first_line_of_every_script_closes_its_files() {
    assert!(crate::stalwart_plan::PRELUDE.starts_with("umask 077\n"));
}

/// The user number of the mail server in the tests, and the one of another account.
pub(crate) const SERVER: u32 = 998;
pub(crate) const SOMEBODY: u32 = 1000;
/// `127.0.0.1:8080` as the kernel writes it.
pub(crate) const ADMIN: &str = "0100007F:1F90";

/// The kernel's table of listeners, with ssh in it.
pub(crate) fn table(sockets: &[(&str, u32)]) -> String {
    let head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n".to_string();
    [("00000000:0016", 0)].iter().chain(sockets).fold(head, |text, (at, user)| format!("{text}   0: {at} 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {user}        0 11097 1 00000000695cf427 100 0 0 10 0\n"))
}

#[cfg(unix)]
mod in_a_shell {
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command, time::Duration};

    use azul_storage::testing::TempDir;

    use super::*;
    use crate::{
        access::mail::rotate_admin_script,
        limits::Limits,
        ssh::{HostKey, SshTransport, Target},
        stalwart_plan::{apply_script, mailbox_plan, mailbox_script, mailbox_script_for, Secret},
        test_mail::test_mail,
        words::Outcome,
    };

    /// Every address over IPv6, which the mail server uses in its set-up mode, and `127.0.0.1` in the form of IPv6.
    const ALL: &str = "00000000000000000000000000000000:1F90";
    const MAPPED: &str = "0000000000000000FFFF00000100007F:1F90";
    const RELAY: &str = "{\"@type\":\"create\",\"object\":\"MtaRoute\",\"value\":{\"secret\":\"password-of-the-relay\"}}\n";

    /// A server with stand-ins for `curl`, `systemctl` and the tool of the mail server. Each one writes down how it was called, and which files
    /// lie beside the one that it got.
    struct Bed(TempDir);

    impl Bed {
        fn new(listens: &[(&str, u32)]) -> Bed {
            let bed = Bed(TempDir::new("mail-admin"));
            for folder in ["bin", "etc", "opt/bin"] {
                fs::create_dir_all(bed.at(folder)).unwrap();
            }
            let at = bed.0.path().display().to_string();
            bed.listen(listens);
            fs::write(bed.at("etc/cli.env"), "STALWART_URL=http://127.0.0.1:8080\nSTALWART_USER=admin\nSTALWART_PASSWORD=the-old-password\n").unwrap();
            fs::write(bed.at("etc/stalwart.env"), "STALWART_RECOVERY_ADMIN=admin:old\nSTALWART_PUBLIC_URL=https://mail.example.org\n").unwrap();
            let beside = format!("ls -la \"$(dirname \"$F\")\" >> '{at}/modes'");
            for (name, text) in [
                ("bin/id", format!("if [ \"$2\" = stalwart ]; then echo {SERVER}; else exec /usr/bin/id \"$@\"; fi")),
                ("bin/sudo", "[ \"$1\" = -n ] && shift\nexec \"$@\"".to_string()),
                ("bin/sleep", ":".to_string()),
                // whoever waits for the port has it after a restart
                ("bin/systemctl", format!("if [ -e '{at}/next' ]; then cp '{at}/next' '{at}/tcp'; fi")),
                ("opt/bin/stalwart-cli", format!("echo \"$*\" >> '{at}/calls'\nP=\nfor A; do if [ \"$P\" = --file ]; then F=$A; {beside}; cp \"$F\" '{at}/plan'; fi; P=$A; done")),
                (
                    "bin/curl",
                    format!(
                        "echo \"curl $*\" >> '{at}/calls'\ncase \"$*\" in *smtp://*) exit 0 ;; esac\nP= F= O=\nfor A; do case \"$P\" in -K) F=$A ;; -o) O=$A ;; esac; P=$A; done\n\
                         {beside}; cat \"$F\" >> '{at}/signed-in'\ncase \"$O:$A\" in\n  /dev/null:*) printf 200 ;;\n  :*/session) printf '%s' '{{\"primaryAccounts\":{{\"urn:ietf:params:jmap:mail\":\"a1\"}}}}' ;;\n\
                         \x20 :*) printf '%s' '{{\"methodResponses\":[[\"Email/query\",{{\"total\":1,\"ids\":[\"m1\"]}},\"c\"]]}}' ;;\n\
                         \x20 *) printf '%s' '{{\"methodResponses\":[[\"x:OidcProvider/set\",{{\"updated\":{{\"singleton\":null}}}},\"k\"]]}}' > \"$O\" ;;\nesac"
                    ),
                ),
            ] {
                fs::write(bed.at(name), format!("#!/bin/sh\n{text}\n")).unwrap();
                fs::set_permissions(bed.at(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
            bed
        }

        fn at(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn listen(&self, sockets: &[(&str, u32)]) {
            fs::write(self.at("tcp"), table(sockets)).unwrap();
        }

        /// What a stand-in wrote down; empty when it did not run.
        fn noted(&self, name: &str) -> String {
            fs::read_to_string(self.at(name)).unwrap_or_default()
        }

        /// Runs a script as an account whose new files can be read by everybody.
        fn sh(&self, script: &str) -> Output {
            let at = self.0.path().display().to_string();
            let script = script.replace("/proc/net/tcp", &format!("{at}/tcp")).replace("/etc/stalwart", &format!("{at}/etc")).replace("/opt/stalwart", &format!("{at}/opt"));
            let path = format!("{at}/bin:{}", std::env::var("PATH").unwrap());
            let out = Command::new("sh").arg("-c").arg(format!("umask 022\n{script}")).env("PATH", path).output().unwrap();
            Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() }
        }

        /// The folder of the script and each file in it were closed to every other account.
        fn was_closed(&self) {
            let noted = self.noted("modes");
            let files: Vec<&str> = noted.lines().filter(|line| line.starts_with(['-', 'd']) && !line.ends_with(" ..")).collect();
            assert!(files.len() >= 2, "a folder and a file: {noted}");
            for file in files {
                assert_eq!(&file[4..10], "------", "{file}");
            }
        }
    }

    impl SshTransport for Bed {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }

        fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            Ok(self.sh(script))
        }
    }

    fn reason(output: &Output) -> String {
        why(output, || Words::new("another-reason")).key
    }

    #[test]
    fn whoever_took_the_port_of_the_mail_server_gets_no_password() {
        let script = apply_script(RELAY).unwrap();
        // what goes to 127.0.0.1 reaches the listener with exactly this address before one on all addresses
        for sockets in [&[(ADMIN, SERVER)][..], &[(ALL, SERVER)], &[(ADMIN, SERVER), (ALL, SOMEBODY)]] {
            let bed = Bed::new(sockets);
            let ran = bed.sh(&script);
            assert!(ran.code == 0 && bed.noted("calls").contains("apply --file"), "{sockets:?}: {}", ran.stderr);
        }
        for (sockets, key) in [
            (&[(ADMIN, SOMEBODY)][..], "azworkspace-mail-admin-port"),
            (&[(MAPPED, SOMEBODY)], "azworkspace-mail-admin-port"),
            (&[(ALL, SOMEBODY)], "azworkspace-mail-admin-port"),
            (&[(ADMIN, SOMEBODY), (ALL, SERVER)], "azworkspace-mail-admin-port"),
            (&[], "azworkspace-mail-admin-nobody"),
        ] {
            let bed = Bed::new(sockets);
            let ran = bed.sh(&script);
            assert_eq!((ran.code, reason(&ran).as_str(), bed.noted("calls").as_str()), (1, key, ""), "{sockets:?}");
        }
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        fs::remove_file(bed.at("tcp")).unwrap();
        assert_eq!((reason(&bed.sh(&script)).as_str(), bed.noted("calls").as_str()), ("azworkspace-mail-admin-unknown", ""));
    }

    #[test]
    fn whoever_takes_the_port_during_the_restart_gets_no_password() {
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        fs::write(bed.at("next"), table(&[(ADMIN, SOMEBODY)])).unwrap();
        let ran = bed.sh(&rotate_admin_script());
        assert_eq!((ran.code, reason(&ran).as_str(), bed.noted("calls").as_str()), (1, "azworkspace-mail-admin-port", ""), "{}", ran.stderr);
        assert!(bed.noted("etc/cli.env").contains("STALWART_PASSWORD=the-old-password\n"), "the files are the old ones again");
    }

    #[test]
    fn the_new_password_of_the_administrator_is_in_no_argument_and_in_no_file_for_others() {
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        let ran = bed.sh(&rotate_admin_script());
        assert!(ran.code == 0 && ran.stdout.contains("AZ-ADMIN=new"), "{}", ran.stderr);
        let held = bed.noted("etc/cli.env");
        let new = held.lines().find_map(|line| line.strip_prefix("STALWART_PASSWORD=")).unwrap();
        assert!(new.len() == 48 && held.contains("STALWART_URL=http://127.0.0.1:8080\n") && held.lines().count() == 3, "{held}");
        assert!(bed.noted("signed-in").contains(new) && !bed.noted("calls").contains(new) && !ran.stdout.contains(new));
        bed.was_closed();
    }

    #[test]
    fn a_plan_with_a_password_is_closed_to_the_other_accounts() {
        let typed = Secret::new("typed-by-a-person");
        for script in [
            apply_script(RELAY).unwrap(),
            mailbox_script(&mailbox_plan("anna", "d", None)).unwrap(),
            mailbox_script_for(&mailbox_plan("anna", "d", Some(&typed)), "anna@example.org", Some(&typed)).unwrap(),
        ] {
            let bed = Bed::new(&[(ADMIN, SERVER)]);
            let ran = bed.sh(&script);
            assert_eq!(ran.code, 0, "{}", ran.stderr);
            bed.was_closed();
        }
    }

    #[test]
    fn a_member_with_the_name_of_the_stand_in_keeps_that_name() {
        let mut plan: Value = serde_json::from_str(&mailbox_plan("anna", "d", None)).unwrap();
        plan["value"]["usr-anna"]["description"] = PASSWORD_PLACEHOLDER.into();
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        let ran = bed.sh(&mailbox_script(&format!("{plan}\n")).unwrap());
        let made = ran.stdout.lines().find_map(|line| line.strip_prefix("AZ-SECRET=")).unwrap();
        let applied: Value = serde_json::from_str(&bed.noted("plan")).unwrap();
        let member = &applied["value"]["usr-anna"];
        assert_eq!((member["description"].as_str(), member["credentials"]["0"]["secret"].as_str()), (Some(PASSWORD_PLACEHOLDER), Some(made)));
        assert!(made.len() == 48 && !bed.noted("calls").contains(made), "{}", ran.stderr);
    }

    #[test]
    fn a_typed_password_is_never_replaced() {
        let typed = Secret::new(PASSWORD_PLACEHOLDER);
        let plan = mailbox_plan("anna", "d", Some(&typed));
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        let ran = bed.sh(&mailbox_script_for(&plan, "anna@example.org", Some(&typed)).unwrap());
        assert!(ran.code == 0 && !ran.stdout.contains("AZ-SECRET"), "{}", ran.stderr);
        assert_eq!(bed.noted("plan"), plan);
        // the server shall make one, and the plan has another one already
        assert_eq!(mailbox_script_for(&mailbox_plan("anna", "d", Some(&Secret::new("typed"))), "anna@example.org", None), None);
    }

    #[test]
    fn the_test_mail_signs_in_at_the_mail_server_only() {
        let target = Target { host: "bed".into(), port: 22, user: "u".into(), key_path: "".into(), known_hosts: "".into() };
        let password = Secret::new("it's \"typed\"");
        let bed = Bed::new(&[(ADMIN, SERVER)]);
        let mail = test_mail(&bed, &target, "anna@example.org", &password, &Limits::default()).unwrap();
        assert!(mail.sent && mail.arrived, "{mail:?}");
        assert_eq!(bed.noted("signed-in").lines().next(), Some("user = \"anna@example.org:it's \\\"typed\\\"\""));
        assert!(!bed.noted("calls").contains("typed"), "{}", bed.noted("calls"));
        bed.was_closed();
        let bed = Bed::new(&[(ADMIN, SOMEBODY)]);
        assert_eq!(test_mail(&bed, &target, "anna@example.org", &password, &Limits::default()).unwrap_err().key, "azworkspace-mail-admin-port");
        assert_eq!(bed.noted("signed-in"), "");
    }
}
