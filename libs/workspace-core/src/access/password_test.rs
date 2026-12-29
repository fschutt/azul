use std::{sync::Mutex, time::Duration};

use super::*;
use crate::{
    limits::Limits,
    ssh::{HostKey, Output, SshTransport, Target},
    words::Outcome,
};

fn target() -> Target {
    Target { host: "bed".into(), port: 22, user: "u".into(), key_path: "".into(), known_hosts: "".into() }
}

/// A mail server with one domain and two mailboxes of the same name, as 1.3.2 answers.
struct Server {
    held: Mutex<Held>,
}

#[derive(Clone)]
struct Held {
    /// The credentials of anna@one.example: her password and what else signs in.
    credentials: Vec<&'static str>,
    grants: Vec<&'static str>,
    pushes: usize,
    /// What the server does not do.
    fails: &'static str,
    /// Every change of an account, as it was asked for.
    changes: Vec<Value>,
}

impl Server {
    fn new(credentials: &[&'static str], fails: &'static str) -> Server {
        Server { held: Mutex::new(Held { credentials: credentials.to_vec(), grants: vec!["g1", "g2"], pushes: 2, fails, changes: Vec::new() }) }
    }

    fn held(&self) -> Held {
        self.held.lock().unwrap().clone()
    }

    fn new_password(&self, address: &str, keep: bool) -> Result<(Secret, Ended), Off> {
        MailAccess { ssh: self, target: &target(), limits: &Limits::default() }.new_password(address, keep)
    }
}

fn numbered(credentials: &[&str]) -> Value {
    credentials.iter().enumerate().map(|(n, kind)| (n.to_string(), json!({"@type": kind, "credentialId": format!("c{n}"), "secret": "***"}))).collect::<Map<String, Value>>().into()
}

impl SshTransport for Server {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-no-key"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        let mut held = self.held.lock().unwrap();
        let body: Value = serde_json::from_str(script.split("<<'AZBODY'\n").nth(1).unwrap().split("\nAZBODY\n").next().unwrap()).unwrap();
        let mut answers = Vec::new();
        let mut after = String::new();
        for call in body["methodCalls"].as_array().unwrap() {
            let (method, arguments) = (call[0].as_str().unwrap(), &call[1]);
            let answer = match method {
                "x:Domain/get" => json!({"list": [{"id": "d1", "name": "one.example"}, {"id": "d2", "name": "two.example"}]}),
                "x:Account/query" => json!({"ids": if arguments["filter"]["name"] == "anna" { vec!["a", "b"] } else { Vec::new() }}),
                "x:Account/get" => json!({"list": [
                    {"id": "b", "@type": "User", "name": "anna", "domainId": "d2", "credentials": numbered(&["Password", "AppPassword"])},
                    {"id": "a", "@type": if held.fails == "group" { "Group" } else { "User" }, "name": "anna", "domainId": "d1", "credentials": numbered(&held.credentials)},
                ]}),
                "x:OAuthGrant/get" if held.fails == "grants" => {
                    answers.push(json!(["error", {"type": "forbidden"}, call[2]]));
                    continue;
                }
                "x:OAuthGrant/get" => json!({"list": held.grants.iter().map(|g| json!({"id": g})).collect::<Vec<_>>()}),
                "x:OAuthGrant/set" => {
                    let ids = arguments["destroy"].as_array().unwrap().clone();
                    held.grants.retain(|g| !ids.contains(&json!(g)));
                    json!({"destroyed": ids})
                }
                "x:MailRule/get" if held.fails == "rules" => json!({"list": [{"id": "r1", "isEnabled": true}, {"id": "r2", "isEnabled": false}]}),
                "SieveScript/get" if held.fails == "rules" => json!({"list": [{"id": "s1", "isActive": true}]}),
                "x:MailRule/get" | "SieveScript/get" | "VacationResponse/get" => json!({"list": []}),
                "x:Account/set" if held.fails == "line" => return Err(Words::new("azworkspace-ssh-timeout").arg("host", "bed")),
                "x:Account/set" if held.fails == "set" => json!({"notUpdated": {"a": {"type": "forbidden"}}}),
                "x:Account/set" => {
                    let change = &arguments["update"]["a"];
                    held.changes.push(change.clone());
                    if change.get("credentials").is_some() {
                        held.credentials = if held.fails == "keys" { vec!["Password", "AppPassword"] } else { vec!["Password"] };
                    } else if !held.credentials.contains(&"Password") {
                        held.credentials.push("Password");
                    }
                    if held.fails != "clean-up" {
                        held.grants.clear();
                    }
                    after.push_str("AZ-SECRET=made-by-the-server\n");
                    if held.fails == "store" {
                        after.push_str("AZ-STORED=no\n");
                    }
                    let had: Vec<Value> = (0..held.pushes).map(|n| json!({"id": n.to_string()})).collect();
                    if held.fails != "push" {
                        held.pushes = 0;
                        after.push_str(&format!("AZ-PUSH={}\n", json!({"methodResponses": [["PushSubscription/get", {"list": had}, "p"], ["PushSubscription/set", {}, "d"], ["PushSubscription/get", {"list": []}, "l"]]})));
                    } else {
                        after.push_str("AZ-PUSH=\n");
                    }
                    json!({"updated": {"a": null}})
                }
                other => panic!("{other} was not expected"),
            };
            answers.push(json!([method, answer, call[2]]));
        }
        Ok(Output { stdout: format!("AZ-HTTP=200\nAZ-JMAP={}\n{after}", json!({"methodResponses": answers})), ..Output::default() })
    }
}

const ALL: [&str; 4] = ["AppPassword", "Password", "ApiKey", "Passkey"];

#[test]
fn a_new_password_ends_everything_and_says_what() {
    let server = Server::new(&ALL, "");
    let (secret, ended) = server.new_password("Anna@One.example", false).unwrap();
    assert_eq!(secret.expose(), "made-by-the-server");
    assert_eq!(ended, Ended { app_passwords: 1, api_keys: 1, passkeys: 1, programs: 2, notices: 2, kept: 0, unsure: false, open: Vec::new() });
    let held = server.held();
    assert_eq!((held.credentials.len(), held.grants.len(), held.pushes), (1, 0, 0));
    assert_eq!(held.changes, [json!({"credentials": {"0": {"@type": "Password", "secret": PASSWORD}}})]);
}

#[test]
fn the_app_passwords_stay_when_the_admin_wants_it_and_the_rest_ends_all_the_same() {
    let server = Server::new(&ALL, "");
    let (_, ended) = server.new_password("anna@one.example", true).unwrap();
    assert_eq!(ended, Ended { kept: 3, programs: 2, notices: 2, ..Ended::default() });
    // only the entry of the password is written, at the place where it stands
    assert_eq!(server.held().changes, [json!({"credentials/1/secret": PASSWORD, "credentials/1/expiresAt": null})]);
    assert_eq!(server.held().credentials, ALL);
}

#[test]
fn a_mailbox_with_no_password_gets_one_at_a_free_place() {
    let server = Server::new(&["AppPassword", "ApiKey"], "");
    let (_, ended) = server.new_password("anna@one.example", true).unwrap();
    assert_eq!((ended.kept, ended.open.len()), (2, 0));
    assert_eq!(server.held().changes, [json!({"credentials/2": {"@type": "Password", "secret": PASSWORD}})]);
    assert_eq!(place(&Map::new()), Err(0));
}

#[test]
fn what_the_server_did_not_clean_up_is_ended_here() {
    let server = Server::new(&["Password"], "clean-up");
    let (_, ended) = server.new_password("anna@one.example", false).unwrap();
    assert_eq!((ended.programs, ended.open.len(), server.held().grants.len()), (2, 0, 0));
}

#[test]
fn the_password_is_told_even_when_something_stays_open() {
    for (fails, key) in [("push", "azworkspace-password-notices-open"), ("grants", "azworkspace-password-programs-open"), ("store", "azworkspace-password-not-stored"), ("rules", "azworkspace-password-rules-on")] {
        let (secret, ended) = Server::new(&["Password"], fails).new_password("anna@one.example", false).unwrap();
        assert_eq!(secret.expose(), "made-by-the-server");
        assert_eq!(ended.open.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), [key], "{fails}");
    }
}

#[test]
fn what_the_second_look_finds_is_what_is_said() {
    // the server kept an app password: nothing is called ended
    let (_, ended) = Server::new(&["Password", "AppPassword"], "keys").new_password("anna@one.example", false).unwrap();
    assert!(ended.unsure && ended.app_passwords == 0 && ended.open.iter().any(|w| w.key == "azworkspace-password-keys-open"), "{ended:?}");
    // two rules send mail on: the script and the one that is on
    let (_, ended) = Server::new(&["Password"], "rules").new_password("anna@one.example", false).unwrap();
    assert_eq!(ended.open[0].get("count"), Some("2"));
}

#[test]
fn a_line_that_breaks_during_the_change_says_that_the_old_password_may_be_gone() {
    let off = Server::new(&["Password"], "line").new_password("anna@one.example", false).unwrap_err();
    assert_eq!((off.why.key.as_str(), off.why.get("address")), (UNSURE, Some("anna@one.example")));
}

#[test]
fn a_group_is_no_mailbox() {
    let server = Server::new(&[], "group");
    assert_eq!(server.new_password("anna@one.example", false).unwrap_err().why.key, "azworkspace-password-not-a-mailbox");
    assert!(server.held().changes.is_empty());
}

#[test]
fn a_refusal_gives_no_password_and_a_mailbox_that_is_not_there_is_named() {
    assert!(Server::new(&["Password"], "set").new_password("anna@one.example", false).is_err());
    let server = Server::new(&["Password"], "");
    for nobody in ["ben@one.example", "anna@three.example", "anna"] {
        let off = server.new_password(nobody, false).unwrap_err();
        assert!(off.why.key == GONE && !off.again || off.why.key == "azworkspace-install-script-unsafe", "{nobody}: {:?}", off.why);
    }
    assert!(server.held().changes.is_empty());
}

/// The script itself in a real `sh`, with stand-ins for `curl`, `sudo`, `id` and `install`.
#[cfg(unix)]
mod in_a_shell {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    use azul_storage::testing::TempDir;

    use super::*;
    use crate::mail_admin::mail_admin_test::{table, ADMIN};

    /// A computer whose `curl` answers the change of the account with `answer`.
    struct Real {
        dir: TempDir,
        script: Mutex<String>,
    }

    impl SshTransport for Real {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-no-key"))
        }

        fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            let at = self.dir.path().display().to_string();
            let script = script.replace("/etc/stalwart/cli.env", &format!("{at}/cli.env")).replace("/proc/net/tcp", &format!("{at}/tcp"));
            if script.contains("x:Account/set") {
                *self.script.lock().unwrap() = script.clone();
            }
            let path = format!("{at}/bin:{}", std::env::var("PATH").unwrap());
            let out = Command::new("sh").arg("-c").arg(script).env("PATH", path).output().unwrap();
            Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into(), stderr: String::from_utf8_lossy(&out.stderr).into(), ..Output::default() })
        }
    }

    fn real(set: &str, install: &str) -> Real {
        let dir = TempDir::new("new-password");
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        fs::write(dir.path().join("cli.env"), "STALWART_USER=admin\nSTALWART_PASSWORD=x\n").unwrap();
        // the stand-in for `id` gives this number to every user
        fs::write(dir.path().join("tcp"), table(&[(ADMIN, 1000)])).unwrap();
        let at = dir.path().display().to_string();
        let account = json!({"methodResponses": [["x:Domain/get", {"list": [{"id": "d1", "name": "one.example"}]}, "d"], ["x:Account/query", {"ids": ["a"]}, "q"], ["x:Account/get", {"list": [{"id": "a", "@type": "User", "name": "anna", "domainId": "d1", "credentials": {"0": {"@type": "Password"}}}]}, "a"]]});
        let grants = json!({"methodResponses": [["x:OAuthGrant/get", {"list": []}, "g"], ["x:MailRule/get", {"list": []}, "r"], ["SieveScript/get", {"list": []}, "s"]]});
        let push = json!({"methodResponses": [["PushSubscription/get", {"list": [{"id": "p1"}]}, "p"], ["PushSubscription/set", {}, "d"], ["PushSubscription/get", {"list": []}, "l"]]});
        let curl = format!(
            "#!/bin/sh\nfor A; do case \"$P\" in -K) K=$A ;; --data-binary) B=${{A#@}} ;; -o) O=$A ;; esac; P=$A; done\n\
             echo called >> '{at}/called'\n\
             if [ -z \"$O\" ]; then cat \"$K\" >> '{at}/own'; printf '%s' '{push}'; exit 0; fi\n\
             if grep -q x:Account/set \"$B\"; then cp \"$B\" '{at}/sent'; printf '%s' '{set}' > \"$O\"\n\
             elif grep -q x:OAuthGrant \"$B\"; then printf '%s' '{grants}' > \"$O\"\nelse printf '%s' '{account}' > \"$O\"; fi\nprintf 200\n"
        );
        for (name, text) in [("curl", curl.as_str()), ("sudo", "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n"), ("id", "#!/bin/sh\necho 1000\n"), ("install", install)] {
            let file = dir.path().join("bin").join(name);
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Real { dir, script: Mutex::new(String::new()) }
    }

    fn set_new(real: &Real) -> Result<(Secret, Ended), Off> {
        MailAccess { ssh: real, target: &target(), limits: &Limits::default() }.new_password("anna@one.example", false)
    }

    const DONE: &str = r#"{"methodResponses":[["x:Account/set",{"accountId":"x","updated":{"a":null}},"s"]]}"#;

    #[test]
    fn the_password_that_comes_back_is_the_one_that_was_set_and_the_one_the_account_signs_in_with() {
        let real = real(DONE, "#!/bin/sh\ncase \"$*\" in *stdin*) cat > \"$(dirname \"$0\")/../stored\" ;; esac\n");
        let (secret, ended) = set_new(&real).unwrap();
        assert_eq!((ended.notices, ended.open.len()), (1, 0), "{ended:?}");
        let read = |name: &str| fs::read_to_string(real.dir.path().join(name)).unwrap();
        assert!(secret.expose().len() >= 48 && read("sent").contains(secret.expose()));
        assert!(!read("sent").contains(PASSWORD));
        assert_eq!(read("own"), format!("user = \"anna@one.example:{}\"\n", secret.expose()));
        assert_eq!(read("stored"), secret.expose());
        assert!(!real.script.lock().unwrap().contains(secret.expose()), "the app does not know it before");
    }

    #[test]
    fn somebody_else_on_the_port_of_the_mail_server_is_asked_nothing() {
        let real = real(DONE, "#!/bin/sh\n");
        fs::write(real.dir.path().join("tcp"), table(&[(ADMIN, 1001)])).unwrap();
        assert_eq!(set_new(&real).unwrap_err().why.key, "azworkspace-mail-admin-port");
        assert!(!real.dir.path().join("called").exists());
    }

    #[test]
    fn a_file_that_cannot_be_written_does_not_lose_the_password() {
        let (secret, ended) = set_new(&real(DONE, "#!/bin/sh\nexit 1\n")).unwrap();
        assert!(!secret.expose().is_empty());
        assert_eq!(ended.open.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), ["azworkspace-password-not-stored"]);
    }

    #[test]
    fn a_change_that_was_refused_or_not_understood_touches_nothing_else() {
        for answer in [r#"{"methodResponses":[["x:Account/set",{"notUpdated":{"a":{"type":"forbidden"}}},"s"]]}"#, r#"{"methodResponses":[["error",{"type":"invalidArguments"},"s"]]}"#] {
            let real = real(answer, "#!/bin/sh\ntouch \"$(dirname \"$0\")/../stored\"\n");
            assert!(set_new(&real).is_err());
            assert!(!real.dir.path().join("own").exists() && !real.dir.path().join("stored").exists(), "{answer}");
        }
    }
}
