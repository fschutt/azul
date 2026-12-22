//! The key goes to the server, is tried, changed and taken away. The scripts run for real in `sh`, with
//! stand-ins for the programs of the system that write down how they were called.

use super::*;

const SECRET: &str = "s3cret/With+Signs$(id)`id`'\"\\n%s";
const ID: &str = "AZKEXAMPLE1234";

fn key(id: &str, secret: &str) -> UploadKey {
    UploadKey { access_key_id: Secret::new(id), secret_access_key: Secret::new(secret), session_token: None, expires: Some(1_900_000_000) }
}

#[test]
fn the_key_is_in_no_text_that_is_shown_or_printed() {
    let key = key(ID, SECRET);
    assert!(give_script(&key).unwrap().expose().contains("AZKEXAMPLE1234"));
    let shown = give_shown();
    assert!(shown.contains("***") && !shown.contains(ID));
    assert_eq!(format!("{key:?}"), "UploadKey(***)");
    let note = KeyNote::of(&key, "s1", 7);
    assert_eq!((note.tail.as_str(), note.since, note.expires), ("1234", 7, Some(1_900_000_000)));
    let kept = serde_json::to_string(&note).unwrap();
    assert!(!kept.contains(ID) && !kept.contains("s3cret"), "{kept}");
    assert_eq!(KeyNote::of(&self::key("ab", "x"), "s1", 7).tail, "ab");
}

#[test]
fn a_key_that_cannot_be_one_is_refused_with_its_field() {
    let field = |key: UploadKey| give_script(&key).unwrap_err().get("field").map(str::to_string);
    assert_eq!(field(key("", "x")).as_deref(), Some("id"));
    assert_eq!(field(key("a b", "x")).as_deref(), Some("id"));
    assert_eq!(field(key("a", "x\nAZLIN_UPLOAD_KEY\nid")).as_deref(), Some("secret"));
    assert_eq!(field(key("a", &"x".repeat(MAX_KEY_CHARS + 1))).as_deref(), Some("secret"));
    let mut with_token = key("a", "x");
    with_token.session_token = Some(Secret::new(""));
    assert_eq!(field(with_token).as_deref(), Some("token"));
}

#[test]
fn what_the_program_says_about_the_key_becomes_an_answer_or_words() {
    let limits = Limits::default();
    let of = |text: &str| parse_try(text, &limits);
    assert_eq!(of("DRIVE=d\nKEY_REACH=drop\nAZ-STATE=unchanged\n"), Ok(Reach::Drop));
    assert_eq!(of("DRIVE=d\nKEY_REACH=wide\nAZ-STATE=unchanged\n"), Ok(Reach::Wide));
    let words = |text: &str| of(text).unwrap_err().key;
    assert_eq!(words("AZ-STATE=drift\nAZ-DRIFT=storage-denied\n"), "azworkspace-drive-key-denied");
    assert_eq!(words("AZ-STATE=drift\nAZ-DRIFT=storage-down\n"), "azworkspace-sync-code-storage-down");
    assert_eq!(words("AZ-STATE=drift\nAZ-DRIFT=link-bad:bucket\n"), "azworkspace-drive-link-bad");
    // a program that does not say how far the key reaches is not believed
    assert_eq!(words("DRIVE=d\nAZ-STATE=unchanged\n"), "azworkspace-drive-key-old-program");
    assert_eq!(words(""), "azworkspace-drive-key-old-program");
    // a problem wins over the reach
    assert_eq!(words("KEY_REACH=drop\nAZ-STATE=drift\nAZ-DRIFT=clock-skew\n"), "azworkspace-sync-code-clock");
}

#[test]
fn the_policy_names_the_folder_of_the_copies_and_nothing_else() {
    let read = |endpoint: &str| -> Vec<serde_json::Value> {
        let value: serde_json::Value = serde_json::from_str(&policy_text("mail-drops", endpoint).unwrap()).unwrap();
        value["Statement"].as_array().unwrap().clone()
    };
    for endpoint in ["https://storage.example.org", "https://s3.eu-central-1.amazonaws.com", "https://amazonaws.com.example.org"] {
        for statement in read(endpoint) {
            assert_eq!((&statement["Effect"], &statement["Resource"]), (&"Allow".into(), &"arn:aws:s3:::mail-drops/.azlin/drop/*".into()));
            assert!(["s3:PutObject", "s3:AbortMultipartUpload"].contains(&statement["Action"].as_str().unwrap()));
        }
    }
    // Amazon S3: an object is made only with the condition that there is none, and the parts of an upload make none
    let amazon = read("https://s3.eu-central-1.amazonaws.com");
    let puts: Vec<&serde_json::Value> = amazon.iter().filter(|s| s["Action"] == "s3:PutObject").map(|s| &s["Condition"]).collect();
    assert_eq!(puts, [&serde_json::json!({ "Null": { "s3:if-none-match": "false" } }), &serde_json::json!({ "Bool": { "s3:ObjectCreationOperation": "false" } })]);
    // another storage may not know these conditions
    for endpoint in ["https://storage.example.org", "https://amazonaws.com.example.org:443/x"] {
        assert!(read(endpoint).iter().all(|s| s["Condition"].is_null()), "{endpoint}");
    }
    for bad in ["", "a\"b", "UPPER", "a/b", "*"] {
        assert_eq!(policy_text(bad, "https://storage.example.org"), None, "{bad}");
    }
}

#[cfg(unix)]
mod on_a_shell {
    use std::{
        fs,
        io::Write,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::Mutex,
    };

    use super::*;
    use crate::ssh::HostKey;

    /// A server that is a folder: the paths of the scripts lead into it.
    struct Server {
        root: PathBuf,
        /// What `azdrive sync check --online` prints for a key id.
        answers: Vec<(&'static str, &'static str)>,
        scripts: Mutex<usize>,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn program(path: &Path, text: &str) {
        fs::write(path, format!("#!/bin/sh\n{text}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    impl Server {
        fn new(name: &str, answers: &[(&'static str, &'static str)]) -> Server {
            let root = std::env::temp_dir().join(format!("azworkspace-key-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for folder in ["bin", "etc/azlin", "etc/systemd/system", "run", "usr/local/bin"] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            fs::write(root.join("etc/azlin/drive.json"), "{}").unwrap();
            let r = root.display();
            // each stand-in writes its arguments and its environment down first
            let note = format!("echo \"$(basename \"$0\") $*\" >> {r}/calls; env >> {r}/environment\n");
            program(&root.join("bin/id"), "echo 0\n");
            program(&root.join("bin/chown"), &note);
            program(&root.join("bin/install"), &format!("{note}for last; do :; done\ncase \"$*\" in *' -d '*|-d*) mkdir -p \"$last\" ;; *) : > \"$last\" ;; esac\n"));
            // its caller is the shell that does the steps: a test can end it
            program(&root.join("bin/systemd-creds"), &format!("{note}echo $PPID > {r}/run/steps\nfor last; do :; done\nif [ -e {r}/no-seal ]; then exit 1; fi\nod -An -v -to1 | tr -d '\\n' | tr -s ' ' '\\\\' > \"$last\"\n"));
            // a restart of the sync unit opens the sealed file for it, as systemd does; the unit of the deliver side does not come up without the file
            program(
                &root.join("bin/systemctl"),
                &format!("{note}case \"$*\" in\n  'restart azlin-sync.service') rm -rf {r}/run/loaded; if [ -s {r}{UNIT_LINES} ]; then mkdir -p {r}/run/loaded; printf \"$(cat {r}{KEY_FILE})\" > {r}/run/loaded/drive-key; echo up > {r}/run/sync; fi ;;\n  'restart azlin-deliver.service') if [ -s {r}{KEY_FILE} ] && [ ! -e {r}/deliver-broken ]; then echo up > {r}/run/deliver; else rm -f {r}/run/deliver; fi ;;\n  'disable --now azlin-sync.service') if [ ! -e {r}/no-stop ]; then rm -rf {r}/run/loaded {r}/run/sync; fi ;;\n  'disable --now azlin-deliver.service') rm -f {r}/run/deliver ;;\n  'is-active --quiet azlin-sync.service') test -e {r}/run/sync; exit ;;\n  'is-active --quiet azlin-deliver.service') test -e {r}/run/deliver; exit ;;\nesac\n"),
            );
            // a unit of its own for the key that is tried
            program(
                &root.join("bin/systemd-run"),
                &format!("{note}for a; do case \"$a\" in --property=LoadCredentialEncrypted=*) sealed=${{a#*:}} ;; esac; done\nmkdir -p {r}/run/try; printf \"$(cat \"$sealed\")\" > {r}/run/try/drive-key\nwhile [ \"$1\" != {r}{BIN_DIR}/azdrive ]; do shift; done\nc=0; \"$@\" || c=$?\nrm -rf {r}/run/try\nexit $c\n"),
            );
            program(&root.join("bin/sleep"), "exit 0\n");
            if !Path::new("/usr/bin/flock").exists() {
                program(&root.join("bin/flock"), "while [ \"$1\" != sh ]; do shift; done\nexec \"$@\"\n");
            }
            let mut check = format!("{note}while [ -e {r}/slow ]; do /bin/sleep 0.05; done\nif [ -e {r}/kill ]; then kill -9 $(cat {r}/run/steps); fi\n");
            for (id, answer) in answers {
                check.push_str(&format!("if grep -q '\"{id}\"' {r}/run/try/drive-key; then printf '%s\\n' {answer}; fi\n"));
            }
            program(&root.join("usr/local/bin/azdrive"), &check);
            Server { root, answers: answers.to_vec(), scripts: Mutex::new(0) }
        }

        fn has(&self, path: &str) -> bool {
            self.root.join(path.trim_start_matches('/')).exists()
        }

        fn loaded(&self) -> String {
            fs::read_to_string(self.root.join("run/loaded/drive-key")).unwrap_or_default()
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.root.join(name)).unwrap_or_default()
        }
    }

    impl SshTransport for Server {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Err(Words::new("azworkspace-ssh-unreachable"))
        }

        fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            *self.scripts.lock().unwrap() += 1;
            assert!(!self.answers.is_empty());
            let r = self.root.display().to_string();
            let script = script
                .replace("/run/credentials/azlin-sync.service/", &format!("{r}/run/loaded/"))
                .replace("/run/credentials/azlin-key-try.service/", &format!("{r}/run/try/"))
                .replace(LOCK, &format!("{r}/run/key.lock"))
                .replace("/etc/", &format!("{r}/etc/"))
                .replace(BIN_DIR, &format!("{r}{BIN_DIR}"));
            let path = format!("{r}/bin:{}", std::env::var("PATH").unwrap_or_default());
            let mut child = Command::new("sh").arg("-s").env("PATH", path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            Ok(Output { code: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned(), ..Output::default() })
        }
    }

    fn target() -> Target {
        Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
    }

    const FINE: &str = "KEY_REACH=drop AZ-STATE=unchanged";
    const WIDE: &str = "KEY_REACH=wide AZ-STATE=unchanged";
    const REFUSED: &str = "AZ-STATE=drift AZ-DRIFT=storage-denied";

    fn give(server: &Server, id: &str) -> Outcome<()> {
        give_key(server, &target(), &key(id, SECRET), &Limits::default())
    }

    #[test]
    fn a_good_key_is_sealed_loaded_and_both_units_start() {
        let server = Server::new("good", &[("AZKGOOD", FINE)]);
        assert_eq!(give(&server, "AZKGOOD"), Ok(()));
        let loaded: serde_json::Value = serde_json::from_str(&server.loaded()).unwrap();
        assert_eq!(loaded["secret_access_key"], SECRET, "every sign of the secret arrives");
        assert_eq!((loaded["expire"].as_u64(), loaded["version"].as_u64()), (Some(1_900_000_000), Some(1)));
        assert!(server.has("run/sync") && server.has("run/deliver"));
        assert!(server.read(UNIT_LINES.trim_start_matches('/')).contains("LoadCredentialEncrypted=drive-key:"));
        assert!(!server.has(KEY_BEFORE) && !server.has(&format!("{KEY_FILE}.new")));
        // the sealed file does not hold the secret, and no program got it as an argument or in its environment
        for name in [KEY_FILE.trim_start_matches('/'), "calls", "environment"] {
            let text = server.read(name);
            assert!(!text.is_empty() && !text.contains("s3cret") && !text.contains("AZKGOOD"), "{name}");
        }
    }

    #[test]
    fn a_key_that_may_do_more_never_gets_into_the_copy_program() {
        let server = Server::new("wide", &[("AZKWIDE", WIDE)]);
        assert_eq!(give(&server, "AZKWIDE").unwrap_err().key, "azworkspace-drive-key-wide");
        assert!(!server.has(KEY_FILE) && !server.has(UNIT_LINES) && !server.has("run/loaded") && !server.has(&format!("{KEY_FILE}.new")));
        assert!(!server.has("run/sync") && !server.has("run/deliver"));
        assert!(!server.read("calls").contains("restart"), "no unit was started with it");
    }

    #[test]
    fn a_change_keeps_the_key_before_until_the_new_one_works() {
        let server = Server::new("change", &[("AZKONE", FINE), ("AZKTWO", FINE), ("AZKBAD", REFUSED), ("AZKWIDE", WIDE)]);
        give(&server, "AZKONE").unwrap();
        for (id, words) in [("AZKBAD", "azworkspace-drive-key-denied"), ("AZKWIDE", "azworkspace-drive-key-wide")] {
            fs::remove_file(server.root.join("calls")).unwrap();
            assert_eq!(give(&server, id).unwrap_err().key, words);
            assert!(!server.read("calls").contains("restart"), "the copy is not even stopped for it");
            assert!(server.loaded().contains("AZKONE"), "the copy goes on with the key before");
            assert!(server.has("run/sync") && server.has("run/deliver") && !server.has(KEY_BEFORE));
        }
        give(&server, "AZKTWO").unwrap();
        assert!(server.loaded().contains("AZKTWO"));
        assert!(!server.has(KEY_BEFORE), "the old key is gone from the server");
        forget_key(&server, &target(), &Limits::default()).unwrap();
        assert!(!server.has(KEY_FILE) && !server.has(UNIT_LINES) && !server.has("run/loaded") && !server.has("run/deliver"));
        // once more: nothing to take away is fine
        forget_key(&server, &target(), &Limits::default()).unwrap();
    }

    #[test]
    fn a_script_that_arrives_in_part_changes_nothing() {
        let server = Server::new("cut", &[("AZKONE", FINE), ("AZKTWO", FINE)]);
        give(&server, "AZKONE").unwrap();
        let before = server.read("calls");
        let script = give_script(&key("AZKTWO", SECRET)).unwrap();
        let text = script.expose();
        for part in [text.len() / 3, text.find("trap back EXIT").unwrap(), text.find("AZKTWO").unwrap() + 3, text.len() - 5, text.len() - 2] {
            let _broken = server.run(&target(), &text[..part], Duration::from_secs(5));
            assert_eq!(server.read("calls"), before, "{part} of {}", text.len());
        }
        assert!(server.loaded().contains("AZKONE"));
    }

    fn until(what: impl Fn() -> bool) {
        for _ in 0..400 {
            if what() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("it did not happen");
    }

    /// The steps are killed while a key is tried (a server that runs out of memory, a power cut): the key in use
    /// is the one before, and the next change is not hindered.
    #[test]
    fn a_run_that_is_killed_leaves_the_key_in_use_alone() {
        let server = Server::new("killed", &[("AZKONE", FINE), ("AZKWIDE", WIDE), ("AZKTWO", FINE)]);
        give(&server, "AZKONE").unwrap();
        let sealed = server.read(KEY_FILE.trim_start_matches('/'));
        fs::write(server.root.join("kill"), "").unwrap();
        assert_eq!(give(&server, "AZKWIDE").unwrap_err().key, "azworkspace-drive-key-failed");
        assert_eq!(server.read(KEY_FILE.trim_start_matches('/')), sealed);
        assert!(server.loaded().contains("AZKONE") && server.has("run/sync") && server.has("run/deliver"));
        fs::remove_file(server.root.join("kill")).unwrap();
        give(&server, "AZKTWO").unwrap();
        assert!(server.loaded().contains("AZKTWO") && !server.has(&format!("{KEY_FILE}.new")));
    }

    /// Two runs at once (a connection that broke while its script goes on, and a second press): one after the other,
    /// and what the second one says is what the server has.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_run_waits_for_the_first() {
        let server = Server::new("two", &[("AZKONE", FINE), ("AZKBAD", REFUSED), ("AZKTWO", FINE)]);
        give(&server, "AZKONE").unwrap();
        fs::write(server.root.join("slow"), "").unwrap();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| give(&server, "AZKBAD"));
            until(|| server.read("run/try/drive-key").contains("AZKBAD"));
            let second = scope.spawn(|| give(&server, "AZKTWO"));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!second.is_finished() && server.read("run/try/drive-key").contains("AZKBAD"), "the second does not touch the first's files");
            fs::remove_file(server.root.join("slow")).unwrap();
            assert_eq!(first.join().unwrap().unwrap_err().key, "azworkspace-drive-key-denied");
            assert_eq!(second.join().unwrap(), Ok(()));
        });
        assert!(server.loaded().contains("AZKTWO") && server.has("run/sync") && server.has("run/deliver"));
        assert!(!server.has(KEY_BEFORE));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_run_that_waited_too_long_says_so_and_does_nothing() {
        let server = Server::new("busy", &[("AZKONE", FINE)]);
        let r = server.root.display().to_string();
        let script = |steps: &str| format!("{PRELUDE}{}alone </dev/null\n", alone(steps, 0));
        fs::write(server.root.join("slow"), "").unwrap();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| server.run(&target(), &script(&format!("echo in > {r}/run/in; while [ -e {r}/slow ]; do /bin/sleep 0.05; done")), Duration::from_secs(9)));
            until(|| server.has("run/in"));
            let second = server.run(&target(), &script(&format!("echo second > {r}/run/in")), Duration::from_secs(9)).unwrap();
            assert_eq!((second.code, second.stderr.trim()), (75, "AZ-ERROR=busy"));
            assert_eq!(said(&second).key, "azworkspace-drive-key-busy");
            fs::remove_file(server.root.join("slow")).unwrap();
            assert_eq!(first.join().unwrap().unwrap().code, 0);
        });
        assert_eq!(server.read("run/in"), "in\n");
    }

    /// The storage takes the key, and the copy program ends all the same: that is no "the copy runs".
    #[test]
    fn a_copy_program_that_does_not_stay_up_is_said() {
        let server = Server::new("broken", &[("AZKONE", FINE), ("AZKTWO", FINE)]);
        fs::write(server.root.join("deliver-broken"), "").unwrap();
        assert_eq!(give(&server, "AZKONE").unwrap_err().key, "azworkspace-drive-key-not-running");
        assert!(!server.has(KEY_FILE) && !server.has(UNIT_LINES) && !server.has("run/sync"));
        fs::remove_file(server.root.join("deliver-broken")).unwrap();
        give(&server, "AZKONE").unwrap();
        fs::write(server.root.join("deliver-broken"), "").unwrap();
        assert_eq!(give(&server, "AZKTWO").unwrap_err().key, "azworkspace-drive-key-not-running");
        assert!(server.loaded().contains("AZKONE") && !server.has(KEY_BEFORE), "the key before is back");
    }

    #[test]
    fn a_side_that_does_not_stop_is_no_removed_key() {
        let server = Server::new("nostop", &[("AZKONE", FINE)]);
        give(&server, "AZKONE").unwrap();
        fs::write(server.root.join("no-stop"), "").unwrap();
        assert_eq!(forget_key(&server, &target(), &Limits::default()).unwrap_err().key, "azworkspace-drive-key-still-running");
        fs::remove_file(server.root.join("no-stop")).unwrap();
        forget_key(&server, &target(), &Limits::default()).unwrap();
    }

    #[test]
    fn a_program_that_says_nothing_about_the_key_is_no_yes() {
        let server = Server::new("silent", &[("AZKONE", "DRIVE=d AZ-STATE=unchanged")]);
        assert_eq!(give(&server, "AZKONE").unwrap_err().key, "azworkspace-drive-key-old-program");
        assert!(!server.has(KEY_FILE) && !server.has("run/loaded"));
    }

    #[test]
    fn a_server_that_cannot_seal_gets_no_key() {
        let server = Server::new("noseal", &[("AZKGOOD", FINE)]);
        fs::write(server.root.join("no-seal"), "").unwrap();
        assert_eq!(give(&server, "AZKGOOD").unwrap_err().key, "azworkspace-drive-key-no-seal");
        assert!(!server.has(KEY_FILE) && !server.has(&format!("{KEY_FILE}.new")) && !server.has("run/loaded"));
    }

    #[test]
    fn a_server_without_the_link_is_told_so() {
        let server = Server::new("nolink", &[("AZKGOOD", FINE)]);
        fs::remove_file(server.root.join("etc/azlin/drive.json")).unwrap();
        assert_eq!(give(&server, "AZKGOOD").unwrap_err().key, "azworkspace-drive-key-no-link");
        assert!(!server.has(KEY_FILE));
    }
}
