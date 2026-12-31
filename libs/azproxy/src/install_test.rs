use std::process::{Command, Stdio};

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::scripted::{output, Scripted};

/// A program header that says "64-bit little-endian ELF for `machine`".
fn elf(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[6] = 1;
    bytes[16] = 2;
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes
}

/// `sh -n`: the shell reads the script and says whether it parses, and runs none of it.
fn parses(script: &str) -> bool {
    use std::io::Write as _;
    let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
    true
}

const PROBE_OK: &str = "KERNEL=Linux\nARCH=x86_64\nPRIVILEGE=sudo\nSYSTEMD=1\nINSTALLED=\nSTAGE=ok\n";

#[test]
fn a_target_is_user_host_and_an_optional_port() {
    assert_eq!(parse_target("deploy@example.org").unwrap(), ("deploy@example.org".to_string(), 22));
    assert_eq!(parse_target("deploy@10.0.0.1:2222").unwrap(), ("deploy@10.0.0.1".to_string(), 2222));
    for bad in ["", "example.org", "u@h:0", "u@h:70000", "u@h:x", "-u@h", "u@h x"] {
        assert_eq!(parse_target(bad).unwrap_err().exit, 64, "{bad:?}");
    }
}

const CONTROL: &str = "azproxy-control-public 1\nsuite 3\nkey 00ff\n";

#[test]
fn the_scripts_are_valid_shell() {
    assert!(parses(&probe_script("/tmp/azlin-stage.azproxy-0011223344556677", &Instance::default())));
    let user = Instance::new(Some("two")).unwrap().in_mode(Mode::User);
    assert!(parses(&probe_script("/tmp/azlin-stage.azproxy-00", &user)));
    assert!(parses(&install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "127.0.0.1", 8081, true, Some("https-bind 0.0.0.0\nhttps-port 8443\nredirect-port 8080\n"), None, CONTROL, &user)));
    assert!(parses(&check_script(&user)));
    assert!(parses(&install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "0.0.0.0", 8080, false, None, None, CONTROL, &Instance::default())));
    assert!(parses(&install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "127.0.0.1", 80, true, None, None, CONTROL, &Instance::default())));
    assert!(parses(&install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "127.0.0.1", 8080, true, Some("https-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\n"), None, CONTROL, &Instance::default())));
    assert!(parses(&check_script(&Instance::default())));
}

#[test]
fn the_install_script_checks_the_hash_before_it_changes_anything_and_keeps_what_is_as_wanted() {
    let script = install_script("/tmp/azlin-stage.azproxy-00", &"cd".repeat(32), "0.0.0.0", 8080, false, None, None, CONTROL, &Instance::default());
    let hash_at = script.find("AZ-ERROR=checksum").unwrap();
    let first_change = script.find("useradd").unwrap();
    assert!(hash_at < first_change, "the hash is checked before the first change");
    let want = format!("WANT='{}'", "cd".repeat(32));
    for line in [want.as_str(), "BIND='0.0.0.0'", "PORT=8080", "FORCE=0", "AZ-ERROR=binary-does-not-run", "cmp -s", "systemctl restart azproxy.service"] {
        assert!(script.contains(line), "{line}");
    }
    assert!(install_script("/tmp/x", "ab", "0.0.0.0", 1, true, None, None, CONTROL, &Instance::default()).contains("FORCE=1"));
    // The poll interval of a new settings file is the default of the program, not a number of its own.
    assert!(script.contains(&format!("POLL={}\n", Config::default().poll_seconds)), "{script}");
}

#[test]
fn the_probe_answer_must_say_a_linux_server_with_systemd_and_the_right_to_install() {
    let facts = |text: &str| parse_probe(&Output { stdout: text.to_string(), ..Output::default() }, Mode::System);
    let ok = facts(PROBE_OK).unwrap();
    assert_eq!((ok.arch.as_str(), ok.triple, ok.installed.as_str()), ("x86_64", "x86_64-unknown-linux-musl", ""));
    assert_eq!(facts(&PROBE_OK.replace("x86_64", "aarch64").replace("INSTALLED=", "INSTALLED=azproxy 0.0.9")).unwrap().installed, "azproxy 0.0.9");
    for (bad, code) in [(PROBE_OK.replace("Linux", "Darwin"), "not-linux"), (PROBE_OK.replace("x86_64", "riscv64"), "cpu"), (PROBE_OK.replace("sudo", "none"), "no-sudo"), (PROBE_OK.replace("SYSTEMD=1", "SYSTEMD=0"), "no-systemd"), (PROBE_OK.replace("STAGE=ok", "STAGE=no"), "no-stage"), (String::new(), "not-linux")] {
        assert_eq!(facts(&bad).unwrap_err().code, code, "{bad}");
    }
}

#[test]
fn a_program_is_for_the_cpu_its_header_says() {
    assert_eq!(elf_arch(&elf(0x3e)).unwrap(), "x86_64");
    assert_eq!(elf_arch(&elf(0xb7)).unwrap(), "aarch64");
    assert_eq!(elf_arch(&elf(0x28)).unwrap_err().code, "not-elf");
    let mut macho = elf(0x3e);
    macho[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
    assert_eq!(elf_arch(&macho).unwrap_err().code, "not-elf");
    assert_eq!(elf_arch(b"short").unwrap_err().code, "not-elf");
    let mut big_endian = elf(0x3e);
    big_endian[5] = 2;
    assert!(elf_arch(&big_endian).is_err());
}

#[test]
fn the_program_is_the_one_named_or_the_one_beside_this_program_or_an_error_that_says_what_to_build() {
    let dir = TempDir::new("azproxy-install");
    let file = dir.path().join("azproxy-x86_64-unknown-linux-musl");
    assert!(find_binary(None, Some(dir.path()), None, "x86_64-unknown-linux-musl").unwrap_err().message.contains("cargo build --release --no-default-features --features server --target x86_64-unknown-linux-musl"));
    std::fs::write(&file, elf(0x3e)).unwrap();
    assert_eq!(find_binary(None, Some(dir.path()), None, "x86_64-unknown-linux-musl").unwrap(), file);
    assert_eq!(find_binary(Some(&file), None, None, "x").unwrap(), file);
    assert_eq!(find_binary(Some(&dir.path().join("none")), Some(dir.path()), None, "x").unwrap_err().code, "no-binary");
}

struct Bench {
    dir: TempDir,
    home: Home,
    ssh: Scripted,
    args: InstallArgs,
}

fn bench(answers: Vec<azworkspace_core::words::Outcome<Output>>) -> Bench {
    let dir = TempDir::new("azproxy-install");
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "not a real key").unwrap();
    let binary = dir.path().join("azproxy");
    std::fs::write(&binary, elf(0x3e)).unwrap();
    let ssh = Scripted::new(1).answering(answers);
    let args = InstallArgs { ssh: "deploy@example.org".to_string(), key, binary: Some(binary), host_key: Some(ssh.key.fingerprint.clone()), ..InstallArgs::default() };
    Bench { home: Home::new(dir.path().join("home")), dir, ssh, args }
}

fn answers(changed: &str) -> Vec<azworkspace_core::words::Outcome<Output>> {
    vec![
        output(0, PROBE_OK, ""),
        output(0, &format!("BRIDGE_PUBLIC={}\nLINK_ID={}\nVERSION=azproxy 0.1.0\nAZ-STATE={changed}\n", "ab".repeat(32), "ab".repeat(48)), ""),
        output(0, "SERVICE=active\nBIND=0.0.0.0\nPORT=8080\nHTTP=503\n", ""),
    ]
}

fn go(bench: &Bench) -> (Result<Installed, Failure>, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = run(&bench.ssh, &bench.home, &bench.args, None, &mut |_| false, &mut OsRng, &mut out, &mut err);
    (result, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn an_install_goes_through_four_steps_and_ends_with_the_next_command() {
    let bench = bench(answers("changed"));
    let (result, out, err) = go(&bench);
    result.unwrap();
    for step in ["[1/4] connected to deploy@example.org:22", "[2/4] copying", "[3/4] installing", "[4/4] checking"] {
        assert!(err.contains(step), "{step}\n{err}");
    }
    assert_eq!(out.lines().last(), Some("Next: azproxy deploy FOLDER --site HOST --proxy example.org"));
    assert!(out.contains("azproxy 0.1.0 is installed on deploy@example.org as \"example.org\" (changed)"), "{out}");
    assert!(out.contains("it answers on port 8080 (HTTP 503: no page yet)"), "{out}");
    let record = bench.home.record("example.org").unwrap();
    assert_eq!((record.port, record.bridge_public, record.ssh_port), (8080, vec![0xab; 32], 22));
    assert_eq!(bench.ssh.scripts().len(), 3);
    let copies = bench.ssh.copies();
    assert_eq!(copies.len(), 1);
    assert!(copies[0].1.starts_with("/tmp/azlin-stage.azproxy-") && copies[0].1.ends_with("/azproxy"), "{copies:?}");
    assert!(bench.ssh.scripts()[0].contains(copies[0].1.trim_end_matches("/azproxy")), "the stage folder that was made is the one that was copied to");
    let sha = hex(&Suite::V1.digest(&[&elf(0x3e)]));
    assert!(bench.ssh.scripts()[1].contains(&sha));
    assert!(bench.ssh.scripts().iter().all(|script| !script.contains("id_ed25519")), "no key path in a script");
    let _ = &bench.dir;
}

/// The server of [`bench`] as this computer knows it from an earlier install.
fn known() -> ProxyRecord {
    ProxyRecord { name: "example.org".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/old".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![0xab; 32], link: crate::fixtures::link(0xab), version: "old".to_string(), object: Some("pages/site.sdt".to_string()), drive: Some("folder example.org /srv/drive".to_string()), publisher: Some([7; 32]), instance: None, peer_port: None, mode: crate::unit::Mode::System }
}

/// The same command brings a newer azproxy to a server that has one. Fails when its watch learns of that only by the new file, or goes on with the old program.
#[test]
fn an_install_over_a_server_with_a_watch_tells_it_first_and_starts_it_again() {
    use azlin_watch::board::{Approved, Board, Life, ServerRow, FORM};

    let row = ServerRow { id: known().link.to_string(), name: "example.org".to_string(), life: Life::ThisServer, approved: Approved::NotYet };
    let board = Board { v: FORM, servers: vec![row], ..Board::default() };
    for (changed, starts) in [("changed", 1), ("unchanged", 0)] {
        let mut list = answers(changed);
        // the watch is there, and does not say how the server is: it cannot be told more
        list.insert(1, output(0, &format!("AZ-RC=0\nAZ-JSON={}\nAZ-ERR=\n", board.to_json()), ""));
        list.insert(2, output(0, "", ""));
        list.push(output(0, "", ""));
        let bench = bench(list);
        bench.home.save_record(&known()).unwrap();
        go(&bench).0.unwrap();
        let scripts = bench.ssh.scripts();
        let at = |word: &str| scripts.iter().position(|text| text.contains(word)).unwrap_or_else(|| panic!("{word}: {scripts:?}"));
        assert!(at("alert") < at("AZ-STATE="), "{scripts:?}");
        assert_eq!(scripts.iter().filter(|text| text.contains("try-restart alert-azproxy.service")).count(), starts, "{changed}: {scripts:?}");
    }
}

#[test]
fn an_install_that_finds_everything_as_wanted_says_so_and_keeps_what_was_connected() {
    let mut list = answers("unchanged");
    // a server that is known is asked for its watch, and has none
    list.insert(1, output(0, "", ""));
    let bench = bench(list);
    bench.home.save_record(&known()).unwrap();
    let (result, out, _) = go(&bench);
    result.unwrap();
    assert!(out.contains("(unchanged: it was as wanted)"), "{out}");
    let record = bench.home.record("example.org").unwrap();
    assert_eq!((record.object.as_deref(), record.publisher), (Some("pages/site.sdt"), Some([7; 32])));
    assert_eq!(record.drive.as_deref(), Some("folder example.org /srv/drive"), "the drive of the object is kept with the object");
    assert_eq!(record.version, "azproxy_0.1.0");
}

#[test]
fn a_port_or_a_bind_given_rewrites_the_settings_and_a_name_taken_by_another_server_is_refused() {
    let mut bench = bench(answers("changed"));
    bench.args.port = Some(80);
    bench.args.bind = Some("127.0.0.1".to_string());
    bench.args.name = Some("front".to_string());
    go(&bench).0.unwrap();
    let script = &bench.ssh.scripts()[1];
    assert!(script.contains("FORCE=1") && script.contains("PORT=80") && script.contains("BIND='127.0.0.1'"));
    let other = Bench { ssh: Scripted::new(1).answering(answers("changed")), args: InstallArgs { ssh: "deploy@other.example.org".to_string(), ..bench.args.clone() }, ..bench };
    let taken = go(&other).0.unwrap_err();
    assert_eq!(taken.code, "name-taken");
    assert!(other.ssh.scripts().is_empty());
}

#[test]
fn bad_arguments_are_refused_before_anything_is_asked() {
    let mut bench = bench(answers("changed"));
    bench.args.bind = Some("localhost".to_string());
    assert_eq!(go(&bench).0.unwrap_err().exit, 64);
    bench.args.bind = Some("0.0.0.0".to_string());
    let refused = go(&bench).0.unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "plain-http-public"));
    assert!(bench.ssh.scripts().is_empty());
    bench.args.bind = None;
    bench.args.port = Some(0);
    assert_eq!(go(&bench).0.unwrap_err().exit, 64);
    bench.args.port = None;
    bench.args.name = Some("bad name".to_string());
    assert_eq!(go(&bench).0.unwrap_err().exit, 64);
    bench.args.name = None;
    bench.args.key = bench.dir.path().join("missing-key");
    assert_eq!(go(&bench).0.unwrap_err().code, "no-key");
    assert!(bench.ssh.scripts().is_empty() && bench.ssh.copies().is_empty());
}

#[test]
fn a_program_for_another_cpu_stops_before_the_copy() {
    let bench = bench(answers("changed"));
    std::fs::write(bench.args.binary.as_ref().unwrap(), elf(0xb7)).unwrap();
    let error = go(&bench).0.unwrap_err();
    assert_eq!(error.code, "wrong-cpu");
    assert!(bench.ssh.copies().is_empty());
}

#[test]
fn a_server_that_is_not_confirmed_gets_nothing() {
    let mut bench = bench(answers("changed"));
    bench.args.host_key = None;
    let error = go(&bench).0.unwrap_err();
    assert_eq!(error.code, "host-key-unconfirmed");
    assert!(bench.ssh.scripts().is_empty());
}

#[test]
fn a_hash_that_does_not_match_and_a_service_that_does_not_start_are_failures_that_say_so() {
    let mut list = answers("changed");
    list[1] = output(41, "", "AZ-ERROR=checksum\n");
    let failed = go(&bench(list)).0.unwrap_err();
    assert_eq!(failed.code, "checksum");
    let mut list = answers("changed");
    list[2] = output(0, "SERVICE=failed\nPORT=8080\nHTTP=\nLOG=azproxy[1]: cannot listen on 0.0.0.0:8080\n", "");
    let bench = bench(list);
    let error = go(&bench).0.unwrap_err();
    assert_eq!(error.code, "not-running");
    assert!(error.message.contains("cannot listen on 0.0.0.0:8080") && error.message.contains("\"failed\""), "{}", error.message);
    assert!(bench.home.record("example.org").is_err(), "a proxy that does not run is not remembered");
}

#[test]
fn the_https_lines_are_the_ones_the_settings_file_has() {
    let lines = |args: InstallArgs| https_lines(&args);
    assert_eq!(lines(InstallArgs::default()).unwrap(), None);
    let on = InstallArgs { https_bind: Some("0.0.0.0".to_string()), ..InstallArgs::default() };
    assert_eq!(lines(on.clone()).unwrap().as_deref(), Some("https-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\n"));
    let more = InstallArgs { https_port: Some(8443), redirect_port: Some(0), require_post_quantum: true, ..on.clone() };
    assert_eq!(lines(more).unwrap().as_deref(), Some("https-bind 0.0.0.0\nhttps-port 8443\ngroups post-quantum-only\n"));
    for bad in [
        InstallArgs { https_port: Some(443), ..InstallArgs::default() },
        InstallArgs { require_post_quantum: true, ..InstallArgs::default() },
        InstallArgs { https_bind: Some("example.org".to_string()), ..InstallArgs::default() },
        InstallArgs { https_port: Some(0), ..on.clone() },
        InstallArgs { https_port: Some(80), ..on.clone() },
    ] {
        assert_eq!(lines(bad.clone()).unwrap_err().exit, 64, "{bad:?}");
    }
    let text = format!("{}{}", Config::default().to_text(), lines(on).unwrap().unwrap());
    assert!(Config::parse(&text).unwrap().https.is_some(), "what install adds is what the program reads: {text}");
}

#[test]
fn an_install_with_https_rewrites_the_settings_and_asks_for_a_certificate_next() {
    let mut bench = bench(vec![
        output(0, PROBE_OK, ""),
        output(0, &format!("BRIDGE_PUBLIC={}\nLINK_ID={}\nVERSION=azproxy 0.1.0\nAZ-STATE=changed\n", "ab".repeat(32), "ab".repeat(48)), ""),
        output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\nHTTPS=on\nCERTIFICATE=none\n", ""),
    ]);
    bench.args.https_bind = Some("0.0.0.0".to_string());
    let (result, out, _) = go(&bench);
    result.unwrap();
    let script = &bench.ssh.scripts()[1];
    assert!(script.contains("FORCE=1") && script.contains("HTTPS_GIVEN=1") && script.contains("https-bind 0.0.0.0"), "{script}");
    assert!(out.contains("HTTPS is on, and there is no certificate yet"), "{out}");
    assert_eq!(out.lines().last(), Some("Next: azproxy deploy FOLDER --site HOST --proxy example.org --acme --accept-terms"));
}

#[test]
fn an_install_without_an_https_flag_keeps_the_https_lines_the_server_has() {
    let script = install_script("/tmp/x", "ab", "127.0.0.1", 9000, true, None, None, CONTROL, &Instance::default());
    assert!(script.contains("HTTPS_GIVEN=0") && script.contains("/^https-bind /,$p"), "{script}");
}

#[test]
fn the_install_script_gives_the_proxy_the_public_control_key_before_it_hands_the_folder_to_the_user() {
    let script = install_script("/tmp/x", "ab", "0.0.0.0", 8080, false, None, None, CONTROL, &Instance::default());
    assert!(script.contains("<<'AZPROXY_CONTROL_KEY_END'\nazproxy-control-public 1\nsuite 3\nkey 00ff\nAZPROXY_CONTROL_KEY_END\n"), "{script}");
    let keygen = script.find("keygen --root").unwrap();
    let trust = script.find("trust \"$ROOT/control/owner-control.pub\" --root \"$ROOT\"").unwrap();
    let chown = script.find("chown -R").unwrap();
    assert!(keygen < trust && trust < chown, "the folder of the key is made by the user of the proxy: {script}");
    for word in ["CONTROL=set", "CONTROL=unchanged", "CONTROL=other", "AZ-ERROR=trust"] {
        assert!(script.contains(word), "{word}");
    }
    assert!(!install_script("/tmp/x", "ab", "0.0.0.0", 8080, false, None, None, "azproxy-control-public 1\nsuite 3\nkey 00ff", &Instance::default()).contains("key 00ffAZPROXY"), "the text ends with a line end");
}

#[test]
fn an_install_makes_the_control_key_of_this_computer_and_says_whether_the_proxy_took_it() {
    for (said, want, absent) in [("set", "it takes records signed by the control key of this computer from now on", "--replace"), ("other", "it takes records from another owner key already", "from now on"), ("unchanged", "", "from now on")] {
        let mut replies = answers("changed");
        replies[1] = output(0, &format!("BRIDGE_PUBLIC={}\nLINK_ID={}\nCONTROL={said}\nVERSION=azproxy 0.1.0\nAZ-STATE=changed\n", "ab".repeat(32), "ab".repeat(48)), "");
        let bench = bench(replies);
        let (result, out, err) = go(&bench);
        result.unwrap();
        assert!(out.contains(want) && !out.contains(absent), "{said}: {out}");
        assert!(bench.home.control_key_file().is_file(), "the key is made on this computer");
        let public = crate::records::public_text(&bench.home.control_keys(false).unwrap().keys.verify_keys());
        assert!(bench.ssh.scripts()[1].contains(&public), "the public half is in the script");
        let secret = std::fs::read_to_string(bench.home.control_key_file()).unwrap();
        let seed = secret.lines().nth(2).unwrap().trim_start_matches("seed ");
        assert!(bench.ssh.scripts().iter().all(|script| !script.contains(seed)), "the secret half is in no script");
        assert!(!err.contains(seed) && !out.contains(seed));
    }
}

#[test]
fn a_keyring_that_is_closed_stops_the_install_before_anything_is_sent() {
    use std::sync::Arc;

    use azul_storage::keyring::{GatedKeyring, KeyringGate, MemoryKeyring};

    let mut bench = bench(answers("changed"));
    bench.home = Home::new(bench.dir.path().join("home")).with_keychain(crate::keychain::Keychain::in_keyring(Arc::new(GatedKeyring::new(MemoryKeyring::new(), KeyringGate::closed()))));
    let (result, out, _) = go(&bench);
    assert_eq!(result.unwrap_err().code, "keyring-closed");
    assert!(out.is_empty() && bench.ssh.scripts().is_empty() && bench.ssh.copies().is_empty(), "nothing was sent: {:?}", bench.ssh.scripts());
}

fn two() -> Instance {
    Instance::new(Some("two")).unwrap()
}

#[test]
fn the_scripts_of_an_instance_use_its_own_names_and_none_of_the_first_proxy() {
    let script = install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "127.0.0.1", 18081, true, None, None, CONTROL, &two());
    assert!(parses(&script) && parses(&check_script(&two())));
    for line in [
        "ROOT=/var/lib/azproxy-two\n",
        "CONF=/etc/azproxy/azproxy-two.conf\n",
        "UNIT=/etc/systemd/system/azproxy-two.service\n",
        "if ! id azproxy-two >/dev/null 2>&1; then\n",
        "--shell /usr/sbin/nologin azproxy-two\n",
        "install -d -m 0700 -o azproxy-two -g azproxy-two \"$ROOT\"\n",
        "chown -R -h azproxy-two \"$ROOT\"\n",
        "find \"$ROOT\" -group root -execdir chown -h :azproxy-two {} +\n",
        "print-unit --root \"$ROOT\" --instance two > \"$STAGE/unit\"\n",
        "systemctl enable azproxy-two.service",
        "systemctl start azproxy-two.service",
        "systemctl restart azproxy-two.service",
        "BIN=/usr/local/bin/azproxy\n",
    ] {
        assert!(script.contains(line), "{line:?}\n{script}");
    }
    for never in ["azproxy.service", "ROOT=/var/lib/azproxy\n", "/etc/azproxy/azproxy.conf", " azproxy >/dev/null", "-o azproxy -g", "azproxy:azproxy"] {
        assert!(!script.contains(never), "{never:?} is a name of the first proxy\n{script}");
    }
    let check = check_script(&two());
    for line in ["systemctl is-active azproxy-two.service", "/etc/azproxy/azproxy-two.conf", "find /var/lib/azproxy-two/networks -maxdepth 5", "journalctl -u azproxy-two.service"] {
        assert!(check.contains(line), "{line:?}\n{check}");
    }
    for never in ["azproxy.service", "/etc/azproxy/azproxy.conf", "/var/lib/azproxy "] {
        assert!(!check.contains(never), "{never:?}\n{check}");
    }
}

#[test]
fn the_scripts_of_the_first_proxy_are_what_they_always_were() {
    let script = install_script("/tmp/x", "ab", "0.0.0.0", 8080, false, None, None, CONTROL, &Instance::default());
    for line in ["CONF=/etc/azproxy/azproxy.conf\n", "ROOT=/var/lib/azproxy\n", "UNIT=/etc/systemd/system/azproxy.service\n", "--shell /usr/sbin/nologin azproxy\n", "print-unit --root \"$ROOT\" > \"$STAGE/unit\"\n", "systemctl restart azproxy.service"] {
        assert!(script.contains(line), "{line:?}\n{script}");
    }
    assert!(!script.contains("--instance") && !script.contains("azproxy-two"), "{script}");
    let check = check_script(&Instance::default());
    assert!(check.contains("find /var/lib/azproxy/networks -maxdepth 5") && check.contains("/etc/azproxy/azproxy.conf") && !check.contains("azproxy-"), "{check}");
}

#[test]
fn an_install_of_an_instance_is_a_record_of_its_own_with_its_name_in_it() {
    let mut bench = bench(answers("changed"));
    bench.args.instance = Some("two".to_string());
    bench.args.port = Some(8081);
    let (result, out, err) = go(&bench);
    result.unwrap();
    assert!(err.contains("[4/4] checking that azproxy-two.service is active and answers"), "{err}");
    assert!(out.contains("is installed on deploy@example.org as \"example.org-two\", instance two (changed)"), "{out}");
    let record = bench.home.record("example.org-two").unwrap();
    assert_eq!(record.instance.as_deref(), Some("two"));
    assert_eq!(bench.home.names(), ["example.org-two"], "no record of the first proxy is made or changed");
    let scripts = bench.ssh.scripts();
    assert!(scripts[1].contains("ROOT=/var/lib/azproxy-two\n") && scripts[1].contains("PORT=8081\n"), "{}", scripts[1]);
    assert!(scripts[2].contains("azproxy-two.service"), "{}", scripts[2]);
    assert!(out.contains("Next: azproxy deploy FOLDER --site HOST --proxy example.org-two"), "{out}");
}

#[test]
fn a_name_that_is_no_instance_is_refused_before_the_server_is_asked_anything() {
    for bad in ["", "Two", "2two", "a b", "x;reboot", "../x", "a--b", "-a", "a-", "abcdefghijklmnopqrstuvwxy", "$(id)", "a`id`", "a\nb", "ä"] {
        let mut bench = bench(answers("changed"));
        bench.args.instance = Some(bad.to_string());
        bench.args.port = Some(8081);
        let error = go(&bench).0.unwrap_err();
        assert_eq!(error.exit, 64, "{bad:?}");
        assert!(error.message.contains("lower case letters, digits and dashes"), "{bad:?}: {}", error.message);
        assert!(bench.ssh.scripts().is_empty() && bench.ssh.copies().is_empty(), "{bad:?}: the server was reached");
        assert!(bench.home.names().is_empty() && !bench.home.known_hosts().exists(), "{bad:?}: something was made on this computer");
    }
}

#[test]
fn an_instance_needs_its_own_port_because_two_proxies_cannot_listen_on_one() {
    let mut bench = bench(answers("changed"));
    bench.args.instance = Some("two".to_string());
    let error = go(&bench).0.unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("--port N") && error.message.contains("8080"), "{}", error.message);
    assert!(bench.ssh.scripts().is_empty());
}

#[test]
fn a_record_name_is_never_taken_over_by_another_instance_of_the_same_server() {
    let mut bench = bench(answers("changed"));
    bench.args.name = Some("front".to_string());
    go(&bench).0.unwrap();
    let before = std::fs::read_to_string(bench.home.proxies_dir().join("front")).unwrap();
    let other = Bench { ssh: Scripted::new(1).answering(answers("changed")), args: InstallArgs { instance: Some("two".to_string()), port: Some(8081), ..bench.args.clone() }, ..bench };
    let taken = go(&other).0.unwrap_err();
    assert_eq!(taken.code, "name-taken");
    assert!(taken.message.contains("the first proxy"), "{}", taken.message);
    assert!(other.ssh.scripts().is_empty(), "nothing was sent to the server");
    assert_eq!(std::fs::read_to_string(other.home.proxies_dir().join("front")).unwrap(), before);
    // And the other way round: the name of an instance is not taken over by a proxy that is not one.
    other.home.save_record(&ProxyRecord { name: "second".to_string(), instance: Some("two".to_string()), ..other.home.record("front").unwrap() }).unwrap();
    let back = Bench { ssh: Scripted::new(1).answering(answers("changed")), args: InstallArgs { instance: None, port: None, name: Some("second".to_string()), ..other.args.clone() }, ..other };
    let taken = go(&back).0.unwrap_err();
    assert_eq!(taken.code, "name-taken");
    assert!(taken.message.contains("the instance two"), "{}", taken.message);
    assert!(back.ssh.scripts().is_empty());
}

#[test]
fn the_default_name_of_an_instance_keeps_the_instance_when_the_host_is_long() {
    assert_eq!(default_name("example.org", &Instance::default()), "example.org");
    assert_eq!(default_name("example.org", &two()), "example.org-two");
    let long = "h".repeat(NAME_MAX + 8);
    assert_eq!(default_name(&long, &Instance::default()).len(), NAME_MAX);
    let longest = Instance::new(Some("abcdefghijklmnopqrstuvwx")).unwrap();
    let name = default_name(&long, &longest);
    assert!(name.len() <= NAME_MAX && name.ends_with("-abcdefghijklmnopqrstuvwx") && valid_name(&name), "{name}");
    assert_ne!(default_name(&long, &two()), default_name(&long, &longest), "two instances never get one name");
}

#[test]
fn what_install_did_is_a_value_and_the_lines_are_made_from_it() {
    let bench = bench(answers("changed"));
    let (result, out, _) = go(&bench);
    let done = result.unwrap();
    assert_eq!((done.name.as_str(), done.login.as_str(), done.ssh_port, done.port, done.http.as_str()), ("example.org", "deploy@example.org", 22, 8080, "503"));
    assert_eq!((done.version.as_str(), done.changed, done.instance.clone(), done.follows.clone(), done.wants_certificate), ("azproxy 0.1.0", true, None, None, false));
    assert_eq!(done.next, "azproxy deploy FOLDER --site HOST --proxy example.org");
    assert_eq!(done.to_text(), out, "what is printed is what the value says");
    assert_eq!(Control::Set.word(), "set");
    assert_eq!(Control::Other.word(), "other");
    assert_eq!(Control::Unknown.word(), "unknown");
}

#[test]
fn the_key_is_the_first_default_key_of_the_ssh_folder_or_a_sentence_that_says_to_give_one() {
    let dir = TempDir::new("azproxy-install");
    assert_eq!(default_key(None).unwrap_err().code, "no-key");
    assert_eq!(default_key(Some(dir.path())).unwrap_err().code, "no-key");
    std::fs::write(dir.path().join("id_rsa"), "x").unwrap();
    assert_eq!(default_key(Some(dir.path())).unwrap(), dir.path().join("id_rsa"));
    std::fs::write(dir.path().join("id_ed25519"), "x").unwrap();
    assert_eq!(default_key(Some(dir.path())).unwrap(), dir.path().join("id_ed25519"));
    let failure = default_key(Some(dir.path().join("nothing").as_path())).unwrap_err();
    assert!(failure.message.contains("--key FILE"), "{}", failure.message);
}

fn quiet_lan() -> DiscoverSettings {
    // The question goes to a loopback port where nobody listens, so nobody answers.
    DiscoverSettings { targets: vec!["127.0.0.1:9".parse().unwrap()], bind: "127.0.0.1:0".parse().unwrap(), wait: std::time::Duration::from_millis(100) }
}

#[test]
fn lan_takes_an_address_of_a_local_network_and_refuses_a_public_one() {
    let located = locate_on_lan("deploy@192.168.1.20", &quiet_lan()).unwrap();
    assert_eq!((located.target.as_str(), located.address.to_string(), located.announced), ("deploy@192.168.1.20", "192.168.1.20".to_string(), None));
    assert_eq!(locate_on_lan("deploy@10.0.0.7:2222", &quiet_lan()).unwrap().target, "deploy@10.0.0.7:2222");
    let public = locate_on_lan("deploy@8.8.8.8", &quiet_lan()).unwrap_err();
    assert_eq!((public.exit, public.code.as_str()), (2, "not-lan"));
    assert!(public.message.contains("leave --lan out"), "{}", public.message);
    assert_eq!(locate_on_lan("nobody", &quiet_lan()).unwrap_err().exit, 64);
}

#[test]
fn lan_finds_a_name_that_only_an_announcer_knows_and_says_so_when_nobody_does() {
    use std::sync::{atomic::{AtomicBool, Ordering}, Arc};
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let me = crate::lan::Announcement { program: "azproxy".to_string(), name: "pi.invalid".to_string(), ssh_port: 2200, port: 0, version: "0.1.0".to_string() };
    let announcer = std::thread::spawn(move || crate::lan::announce_on(socket, false, 30, &me, &flag, &mut |_| {}));
    let settings = DiscoverSettings { targets: vec![address], bind: "127.0.0.1:0".parse().unwrap(), wait: std::time::Duration::from_millis(500) };
    let located = locate_on_lan("deploy@pi.invalid", &settings).unwrap();
    assert_eq!((located.target.as_str(), located.announced.as_deref()), ("deploy@127.0.0.1:2200", Some("pi.invalid")));
    let explicit = locate_on_lan("deploy@pi.invalid:2222", &settings).unwrap();
    assert_eq!(explicit.target, "deploy@127.0.0.1:2222");
    stop.store(true, Ordering::Relaxed);
    announcer.join().unwrap().unwrap();
    let missing = locate_on_lan("deploy@other.invalid", &quiet_lan()).unwrap_err();
    assert_eq!((missing.exit, missing.code.as_str()), (2, "lan-not-found"));
    assert!(missing.message.contains("azproxy announce"), "{}", missing.message);
}

#[test]
fn the_four_steps_are_handed_to_the_caller_as_they_happen_and_the_result_is_a_value() {
    let bench = bench(answers("changed"));
    let mut events: Vec<Event> = Vec::new();
    let mut out = Vec::new();
    let installed = run_with(&bench.ssh, &bench.home, &bench.args, None, &mut |_| false, &mut OsRng, &mut |event| events.push(event.clone()), &mut out).unwrap();
    let steps: Vec<(u8, u8)> = events.iter().filter_map(|event| if let Event::Step { step, of, .. } = event { Some((*step, *of)) } else { None }).collect();
    assert_eq!(steps, [(1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!(events[0].line(), "[1/4] connected to deploy@example.org:22, host key ".to_string() + &bench.ssh.key.fingerprint);
    assert_eq!(installed.name, "example.org");
    assert!(String::from_utf8(out).unwrap().ends_with(&format!("Next: {}\n", installed.next)));
    assert_eq!(Event::Note("the owner key moved".to_string()).line(), "azproxy: the owner key moved");
}

#[test]
fn a_key_in_the_key_store_needs_no_file_and_is_kept_in_the_record_as_a_reference() {
    let mut bench = bench(answers("changed"));
    bench.args.key = crate::sshkey::store_key("azlin-workspace-ssh-main-3f9a");
    let (result, _, _) = go(&bench);
    result.unwrap();
    let text = std::fs::read_to_string(bench.home.proxies_dir().join("example.org")).unwrap();
    assert!(text.contains("\nkey store:azlin-workspace-ssh-main-3f9a\n"), "{text}");
    assert!(!text.contains("PRIVATE"), "no key in the record");
    assert_eq!(bench.home.record("example.org").unwrap().key, crate::sshkey::store_key("azlin-workspace-ssh-main-3f9a"));
    // a name that cannot be one is refused before the server is asked anything
    let mut bad = self::bench(answers("changed"));
    bad.args.key = std::path::PathBuf::from("store:bad name");
    assert_eq!(go(&bad).0.unwrap_err().exit, 64);
    assert!(bad.ssh.scripts().is_empty());
}

#[test]
fn the_firewall_is_named_when_https_is_on_and_a_port_is_not_listed() {
    let mut replies = answers("changed");
    replies[2] = output(0, "SERVICE=active\nBIND=0.0.0.0\nPORT=8080\nHTTP=503\nHTTPS=on\nCERTIFICATE=none\nFIREWALL=ufw\nFIREWALL_CLOSED= 443 80\n", "");
    let mut bench = bench(replies);
    bench.args.https_bind = Some("0.0.0.0".to_string());
    let (result, out, _) = go(&bench);
    let installed = result.unwrap();
    assert_eq!(installed.firewall.as_deref(), Some("the firewall of the server (ufw) does not list port 443 and 80: if visitors cannot connect, open them: sudo ufw allow 443/tcp && sudo ufw allow 80/tcp"));
    assert!(out.contains("the firewall of the server (ufw)") && out.lines().last().unwrap().starts_with("Next: "), "{out}");
    assert_eq!(installed.to_json()["firewall"], installed.firewall.clone().unwrap());
    // HTTPS is off: the ports of visitors do not matter
    let mut replies = answers("changed");
    replies[2] = output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\nHTTPS=off\nFIREWALL=ufw\nFIREWALL_CLOSED= 443 80\n", "");
    assert_eq!(go(&self::bench(replies)).0.unwrap().firewall, None);
}

#[test]
fn the_sentence_about_the_firewall_names_the_command_of_the_firewall_that_is_on() {
    assert_eq!(firewall_sentence(Some("none"), Some(""), &[443, 80]), None);
    assert_eq!(firewall_sentence(Some("ufw"), Some(""), &[443, 80]), None);
    assert_eq!(firewall_sentence(Some("ufw"), None, &[443, 80]), None);
    assert_eq!(firewall_sentence(None, Some(" 443"), &[443, 80]), None);
    assert_eq!(firewall_sentence(Some("ufw"), Some(" 22 9999"), &[443, 80]), None, "only the configured ports of visitors count");
    assert_eq!(firewall_sentence(Some("ufw"), Some(" 80"), &[443, 80]).as_deref(), Some("the firewall of the server (ufw) does not list port 80: if visitors cannot connect, open it: sudo ufw allow 80/tcp"));
    assert_eq!(firewall_sentence(Some("ufw"), Some(" 8443 8080"), &[8443, 8080]).as_deref(), Some("the firewall of the server (ufw) does not list port 8443 and 8080: if visitors cannot connect, open them: sudo ufw allow 8443/tcp && sudo ufw allow 8080/tcp"));
    let sentence = firewall_sentence(Some("firewalld"), Some(" 443 80"), &[443, 80]).unwrap();
    assert!(sentence.contains("(firewalld)") && sentence.contains("sudo firewall-cmd --permanent --add-port=443/tcp && sudo firewall-cmd --permanent --add-port=80/tcp && sudo firewall-cmd --reload"), "{sentence}");
    assert_eq!(firewall_sentence(Some("not-known"), Some(" 443 80"), &[443, 80]).as_deref(), Some("the server did not say whether its firewall lets port 443 and 80 in: if visitors cannot connect, look at the firewall"));
    assert_eq!(firewall_sentence(Some("pf"), Some(" 443"), &[443, 80]), None);
}

#[test]
fn the_proxy_from_flag_is_checked_and_becomes_the_line_the_settings_file_has() {
    let line = |text: Option<&str>| proxy_from_line(&InstallArgs { proxy_from: text.map(str::to_string), ..InstallArgs::default() });
    assert_eq!(line(None).unwrap(), None, "no flag: the server keeps its line");
    assert_eq!(line(Some("none")).unwrap().as_deref(), Some(""), "none takes the line out");
    assert_eq!(line(Some("10.0.0.1, 192.168.0.0/16")).unwrap().as_deref(), Some("10.0.0.1,192.168.0.0/16"));
    for bad in ["", "example.org", "10.0.0.0/33", "0.0.0.0/0", "10.0.0.1,,10.0.0.2"] {
        let error = line(Some(bad)).unwrap_err();
        assert_eq!(error.exit, 64, "{bad:?}");
        assert!(error.message.contains("--proxy-from"), "{}", error.message);
    }
}

/// Runs the part of the install script that writes the settings file, on a settings file in a folder of its own, and gives the file it wrote.
fn rewritten(existing: Option<&str>, https: Option<&str>, proxy_from: Option<&str>) -> Option<String> {
    let dir = TempDir::new("azproxy-install");
    let conf = dir.path().join("azproxy.conf");
    if let Some(text) = existing {
        std::fs::write(&conf, text).unwrap();
    }
    let stage = dir.path().join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let script = install_script(stage.to_str().unwrap(), "ab", "127.0.0.1", 8080, true, https, proxy_from, CONTROL, &Instance::default());
    let header = &script[script.find("\nSTAGE='").unwrap()..script.find("\ntrap ").unwrap()];
    let start = script.find("if ! $SUDO test -f \"$CONF\" || [ \"$FORCE\" = 1 ]; then").unwrap();
    let body = &script[start..script.find("\nKEYS=$(").unwrap()];
    let program = format!("set -eu\nSUDO=\n{header}\nCONF={}\nCHANGED=0\nCONF_CHANGED=0\n{body}\n", conf.display());
    let out = Command::new("sh").arg("-c").arg(&program).output().unwrap();
    assert!(out.status.success(), "{}\n{program}", String::from_utf8_lossy(&out.stderr));
    std::fs::read_to_string(&conf).ok()
}

#[test]
fn the_script_keeps_the_proxy_from_line_and_replaces_or_takes_it_out_when_it_is_given() {
    let kept = "azproxy-config 1\nroot /var/lib/azproxy\nbind 127.0.0.1\nport 8080\npoll 60\nproxy-from 10.0.0.1,192.168.0.0/16\nhttps-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\n";
    let same = rewritten(Some(kept), None, None).unwrap();
    assert_eq!(same, kept, "a rewrite for --port keeps the line and the HTTPS lines");
    assert_eq!(Config::parse(&same).unwrap().proxy_from.to_text(), "10.0.0.1,192.168.0.0/16");
    let new = rewritten(Some(kept), None, Some("172.16.0.0/12")).unwrap();
    assert!(new.contains("poll 60\nproxy-from 172.16.0.0/12\nhttps-bind 0.0.0.0\n") && !new.contains("10.0.0.1"), "{new}");
    assert_eq!(Config::parse(&new).unwrap().proxy_from.to_text(), "172.16.0.0/12");
    let gone = rewritten(Some(kept), None, Some("")).unwrap();
    assert!(!gone.contains("proxy-from") && gone.contains("https-bind 0.0.0.0"), "{gone}");
    assert!(Config::parse(&gone).unwrap().proxy_from.is_empty());
    let fresh = rewritten(None, Some("https-bind 0.0.0.0\nhttps-port 443\nredirect-port 80\n"), Some("10.1.1.1")).unwrap();
    let parsed = Config::parse(&fresh).unwrap();
    assert!(parsed.https.is_some() && parsed.proxy_from.contains("10.1.1.1".parse().unwrap()), "{fresh}");
    let plain = rewritten(None, None, None).unwrap();
    assert!(!plain.contains("proxy-from") && Config::parse(&plain).unwrap().proxy_from.is_empty(), "{plain}");
}

#[test]
fn the_peers_of_a_server_ask_it_on_its_redirect_port_when_that_is_not_80() {
    let said = |text: &str| output(0, text, "").unwrap();
    assert_eq!(peer_port_of(&said("HTTPS=on\nREDIRECT=8080\n")), Some(8080));
    assert_eq!(peer_port_of(&said("HTTPS=on\nREDIRECT=80\n")), None);
    assert_eq!(peer_port_of(&said("HTTPS=off\nREDIRECT=8080\n")), None);
    assert_eq!(peer_port_of(&said("HTTPS=on\nREDIRECT=\n")), None);
    assert!(check_script(&Instance::default()).contains("REDIRECT="));
}

/// An ELF head with one program header of type PT_INTERP that names `loader`.
fn dynamic_elf(loader: &str) -> Vec<u8> {
    let mut bytes = elf(0x3e);
    bytes[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    bytes[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    bytes[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
    let mut header = vec![0u8; 112];
    header[0..4].copy_from_slice(&1u32.to_le_bytes());
    header[56..60].copy_from_slice(&3u32.to_le_bytes());
    header[56 + 8..56 + 16].copy_from_slice(&176u64.to_le_bytes());
    header[56 + 32..56 + 40].copy_from_slice(&(loader.len() as u64 + 1).to_le_bytes());
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(loader.as_bytes());
    bytes.push(0);
    bytes
}

#[test]
fn a_program_that_needs_the_loader_of_the_system_is_named_and_a_static_one_is_not() {
    assert_eq!(elf_interpreter(&dynamic_elf("/lib64/ld-linux-x86-64.so.2")).as_deref(), Some("/lib64/ld-linux-x86-64.so.2"));
    assert_eq!(elf_interpreter(&elf(0x3e)), None);
    assert_eq!(elf_interpreter(b"\x7fELF"), None);
    let mut broken = dynamic_elf("/lib/ld.so");
    broken[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(elf_interpreter(&broken), None, "a table past the end is no loader, and no panic");
}

#[test]
fn a_service_of_the_user_lives_in_the_home_of_the_user_and_needs_no_sudo() {
    let user = Instance::default().in_mode(Mode::User);
    let script = install_script("/tmp/azlin-stage.azproxy-00", &"ab".repeat(32), "127.0.0.1", 8081, true, None, None, CONTROL, &user);
    for line in ["SUDO=''; AS=''", "BIN=$HOME/.local/bin/azproxy", "CONF=$HOME/.config/azproxy/azproxy.conf", "ROOT=$HOME/.local/share/azproxy", "UNIT=$HOME/.config/systemd/user/azproxy.service", "systemctl --user daemon-reload", "systemctl --user restart azproxy.service", "print-unit --root \"$ROOT\" --mode user", "loginctl enable-linger"] {
        assert!(script.contains(line), "{line}\n{script}");
    }
    for absent in ["useradd", "chown", "sudo", "/etc/", "/usr/local/bin", "/var/lib"] {
        assert!(!script.contains(absent), "{absent}\n{script}");
    }
    let check = check_script(&user);
    assert!(check.contains("systemctl --user is-active azproxy.service") && check.contains("journalctl --user -u azproxy.service") && check.contains("$HOME/.local/bin/azproxy probe"), "{check}");
    assert!(!check.contains("sudo -n"), "{check}");
    let probe = probe_script("/tmp/x", &user);
    assert!(probe.contains("systemctl --user show-environment") && probe.contains("ip_unprivileged_port_start") && probe.contains("$HOME/.local/bin/azproxy version"), "{probe}");
    assert!(script.contains("ulimit -n 65536 2>/dev/null || true") && script.contains("setsid \"$BIN\" serve --config \"$CONF\" --root \"$ROOT\"") && script.contains("serve.pid") && script.contains("/proc/$MAINPID/exe"), "{script}");
    assert!(check.contains("serve.pid") && check.contains("HTTPS_PORT="), "{check}");
    assert!(probe.contains("DBUS_SESSION_BUS_ADDRESS") && probe.contains("SHADOW_BIN="), "{probe}");
    // The scripts of a service of the system stay as they were.
    assert!(!probe_script("/tmp/x", &Instance::default()).contains("systemctl --user"));
    assert!(!install_script("/tmp/x", "ab", "0.0.0.0", 1, true, None, None, CONTROL, &Instance::default()).contains("systemctl --user"));
}

#[test]
fn the_probe_of_a_service_of_the_user_allows_detached_fallback_without_systemd() {
    let facts = |text: &str| parse_probe(&Output { stdout: text.to_string(), ..Output::default() }, Mode::User);
    let no_sudo = PROBE_OK.replace("PRIVILEGE=sudo", "PRIVILEGE=none");
    let ok = facts(&format!("{no_sudo}USER_SYSTEMD=1\nPORT_START=80\n")).unwrap();
    assert_eq!(ok.port_start, 80);
    assert_eq!(facts(&format!("{no_sudo}USER_SYSTEMD=1\nPORT_START=\n")).unwrap().port_start, 1024);
    assert!(facts(&format!("{no_sudo}USER_SYSTEMD=0\n")).is_ok());
    assert!(facts(&no_sudo).is_ok());
    assert!(facts(&no_sudo.replace("SYSTEMD=1", "SYSTEMD=0")).is_ok());
    let refused = parse_probe(&Output { stdout: no_sudo.clone(), ..Output::default() }, Mode::System).unwrap_err();
    assert_eq!(refused.code, "no-sudo");
    assert!(refused.message.contains("--mode user"), "{}", refused.message);
    assert_eq!(parse_probe(&Output { stdout: PROBE_OK.replace("SYSTEMD=1", "SYSTEMD=0"), ..Output::default() }, Mode::System).unwrap_err().code, "no-systemd");
}

#[test]
fn a_service_of_the_user_is_refused_a_port_below_what_the_server_lets_a_user_take() {
    let public = InstallArgs { https_bind: Some("0.0.0.0".to_string()), ..InstallArgs::default() };
    assert_eq!(listening_ports(8080, &InstallArgs::default()), vec![8080]);
    assert_eq!(listening_ports(8080, &public), vec![8080, 443, 80]);
    assert_eq!(low_ports(&listening_ports(8080, &public), 1024), vec![443, 80]);
    assert_eq!(low_ports(&listening_ports(8080, &public), 80), Vec::<u16>::new());
    let high = InstallArgs { https_port: Some(8443), redirect_port: Some(0), ..public };
    assert_eq!(low_ports(&listening_ports(8081, &high), 1024), Vec::<u16>::new());
    assert_eq!(low_ports(&[80, 80, 443], 1024), vec![80, 443]);
}

#[test]
fn the_report_of_a_service_of_the_user_says_so_and_names_the_fix_when_it_stops_at_sign_out() {
    let report = Installed { name: "web".to_string(), login: "me@example.org".to_string(), ssh_port: 22, instance: None, mode: Mode::User, lingers: Some(false), version: "azproxy 0.1.0".to_string(), changed: true, port: 8081, http: "503".to_string(), control: Control::Set, wants_certificate: false, only_there: false, follows: None, firewall: None, next: "azproxy deploy FOLDER --site HOST --proxy web".to_string() };
    let text = report.to_text();
    assert!(text.starts_with("azproxy 0.1.0 is installed on me@example.org as \"web\", a service of the user (changed)\n"), "{text}");
    assert!(text.contains("the service stops when me signs out: as root on the server run loginctl enable-linger me\n"), "{text}");
    assert_eq!(report.to_json()["mode"], "user");
    let lingers = Installed { lingers: Some(true), ..report.clone() };
    assert!(!lingers.to_text().contains("signs out"));
    let system = Installed { mode: Mode::System, lingers: None, ..report };
    assert!(!system.to_text().contains("service of the user") && system.to_json()["lingers"].is_null());
}

/// A server with the address `host` that answers the first question with `more` besides.
fn first_install(host: &str, more: &str, change: impl FnOnce(&mut InstallArgs)) -> (Installed, String, String) {
    let mut bench = bench(answers("changed"));
    bench.ssh = Scripted::on(host, 22, 1).answering(
        std::iter::once(output(0, &format!("{PROBE_OK}{more}"), "")).chain(answers("changed").into_iter().skip(1)).collect(),
    );
    bench.args.ssh = format!("root@{host}");
    bench.args.host_key = Some(bench.ssh.key.fingerprint.clone());
    change(&mut bench.args);
    let (result, out, err) = go(&bench);
    let settings = bench.ssh.scripts()[1].clone();
    (result.unwrap_or_else(|failure| panic!("{}: {err}", failure.message)), out, settings)
}

#[test]
fn a_new_server_on_the_internet_is_there_for_visitors_without_a_flag() {
    const NEW: &str = "SETTINGS=0\nFREE_80=1\nFREE_443=1\n";
    let (_, _, asked) = first_install("8.8.8.8", NEW, |args| args.https_bind = Some("0.0.0.0".to_string()));
    let (_, _, by_itself) = first_install("8.8.8.8", NEW, |_| ());
    let lines = |script: &str| script.lines().filter(|line| line.starts_with("https-") || line.contains("redirect-port")).map(str::to_string).collect::<Vec<_>>();
    assert_eq!(lines(&by_itself), lines(&asked), "as with --public");
    let (_, _, plain) = first_install("8.8.8.8", "", |_| ());
    assert_ne!(lines(&plain), lines(&asked), "this bench can tell the two apart");
    for (what, host, more, change) in [
        ("it has settings", "8.8.8.8", "SETTINGS=1\nFREE_80=1\nFREE_443=1\n", None),
        ("another program has the port", "8.8.8.8", "SETTINGS=0\nFREE_80=1\n", None),
        ("it is in the house", "192.168.1.9", NEW, None),
        ("an address was named", "8.8.8.8", NEW, Some("127.0.0.1")),
        ("a network of machines (Tailscale)", "100.64.7.7", NEW, None),
    ] {
        let (_, _, script) = first_install(host, more, |args| args.bind = change.map(str::to_string));
        assert_eq!(lines(&script), lines(&plain), "{what}");
    }
}

#[test]
fn low_port_message_explains_limit_and_lists_all_fixes() {
    let text = low_port_message(&[80, 443], 1024);
    assert!(text.contains("net.ipv4.ip_unprivileged_port_start"), "{text}");
    assert!(text.contains("sysctl -w net.ipv4.ip_unprivileged_port_start=80"), "{text}");
    assert!(text.contains("setcap 'cap_net_bind_service=+ep'"), "{text}");
    assert!(text.contains("--mode system"), "{text}");
    assert!(text.contains("80 and 443"), "{text}");
}

#[test]
fn firewall_hint_includes_ufw_and_nftables_checks() {
    let ufw = firewall_hint(Some("ufw"), Some("80 443"), &[80, 443]).unwrap();
    assert!(ufw.contains("sudo ufw allow 80/tcp") && ufw.contains("sudo nft list ruleset"), "{ufw}");
    let unknown = firewall_hint(Some("not-known"), Some("443"), &[443]).unwrap();
    assert!(unknown.contains("sudo ufw status") && unknown.contains("sudo nft list ruleset"), "{unknown}");
    assert!(firewall_hint(Some("ufw"), Some(""), &[80, 443]).is_none());
}

#[test]
fn external_reachability_message_flags_hoster_firewall_when_open_locally() {
    assert!(external_reachability_message("pages.example.org", 443, true, Ok(())).is_none());
    let blocked = external_reachability_message("pages.example.org", 443, true, Err("connection timed out")).unwrap();
    assert!(blocked.contains("open locally but blocked externally"), "{blocked}");
    assert!(blocked.contains("Netcup"), "{blocked}");
    let closed = external_reachability_message("pages.example.org", 443, false, Err("connection refused")).unwrap();
    assert!(closed.contains("not open locally and not reachable externally"), "{closed}");
    assert!(closed.contains("require sudo"), "{closed}");
    assert!(closed.contains("sudo ufw status"), "{closed}");
}

#[test]
fn low_port_message_for_requires_sudo_when_privilege_is_none() {
    let no_sudo = low_port_message_for(&[443, 80], 1024, "none", "azbuild@example.org", 22, "--public");
    assert!(no_sudo.starts_with("cannot open port 80 and 443: server requires sudo\n"), "{no_sudo}");
    assert!(no_sudo.contains("azproxy install azbuild@example.org --mode system --public"), "{no_sudo}");
    assert!(!no_sudo.contains("ssh -t"), "{no_sudo}");
    assert!(no_sudo.contains("net.ipv4.ip_unprivileged_port_start"), "{no_sudo}");
    let custom_port = sudo_install_command("azbuild@example.org", 2222, "");
    assert_eq!(custom_port, "azproxy install azbuild@example.org:2222 --mode system");
    let with_sudo = low_port_message_for(&[80, 443], 1024, "sudo", "azbuild@example.org", 22, "--public");
    assert!(!with_sudo.contains("server requires sudo"), "{with_sudo}");
    assert!(with_sudo.contains("net.ipv4.ip_unprivileged_port_start"), "{with_sudo}");
}

#[test]
fn run_with_probe_reports_sudo_requirement_and_reachability_warnings() {
    // User mode + PRIVILEGE=none + public ports
    let mut user_bench = bench(vec![output(0, &PROBE_OK.replace("PRIVILEGE=sudo", "PRIVILEGE=none"), "")]);
    user_bench.args.mode = Some(Mode::User);
    user_bench.args.https_bind = Some("0.0.0.0".to_string());
    let err = run_with_probe(
        &user_bench.ssh,
        &user_bench.home,
        &user_bench.args,
        None,
        &mut |_| true,
        &mut OsRng,
        &mut |_| {},
        &mut Vec::new(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, "low-port");
    assert!(err.message.contains("cannot open port 80 and 443: server requires sudo"), "{}", err.message);
    assert!(err.message.contains("azproxy install deploy@example.org --mode system --public"), "{}", err.message);
    assert!(!err.message.contains("ssh -t"), "{}", err.message);

    // System mode + PRIVILEGE=none + public ports
    let mut sys_bench = bench(vec![output(0, &PROBE_OK.replace("PRIVILEGE=sudo", "PRIVILEGE=none"), "")]);
    sys_bench.args.mode = Some(Mode::System);
    sys_bench.args.https_bind = Some("0.0.0.0".to_string());
    let err = run_with_probe(
        &sys_bench.ssh,
        &sys_bench.home,
        &sys_bench.args,
        None,
        &mut |_| true,
        &mut OsRng,
        &mut |_| {},
        &mut Vec::new(),
        None,
    )
    .unwrap_err();
    assert_eq!(err.code, "no-sudo");
    assert!(err.message.contains("cannot open port 80 and 443: server requires sudo"), "{}", err.message);
    assert!(err.message.contains("azproxy install deploy@example.org --mode system --public"), "{}", err.message);
    assert!(err.message.contains("--mode user"), "{}", err.message);
    assert!(!err.message.contains("ssh -t"), "{}", err.message);

    // Reachability warnings during install via probe callback
    let mut replies = answers("changed");
    replies[2] = output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\nHTTPS=on\nHTTPS_PORT=443\nREDIRECT=80\nLOCAL_OPEN= 443\n", "");
    let reach_bench = bench(replies);
    let mut notes = Vec::new();
    let probe = |_host: &str, port: u16| {
        if port == 443 {
            Err("connection timed out".to_string())
        } else {
            Err("connection refused".to_string())
        }
    };
    let installed = run_with_probe(
        &reach_bench.ssh,
        &reach_bench.home,
        &reach_bench.args,
        None,
        &mut |_| true,
        &mut OsRng,
        &mut |event| {
            if let Event::Note(note) = event {
                notes.push(note.clone());
            }
        },
        &mut Vec::new(),
        Some(&probe),
    )
    .unwrap();
    assert_eq!(installed.port, 8080);
    assert!(notes.iter().any(|n| n.contains("port 443") && n.contains("open locally but blocked externally")), "{notes:?}");
    assert!(notes.iter().any(|n| n.contains("port 80") && n.contains("not open locally") && n.contains("require sudo")), "{notes:?}");

    let parsed = Output { stdout: "HTTPS=on\nHTTPS_PORT=8443\nREDIRECT=0\nLOCAL_OPEN= 8443 8080\n".to_string(), ..Output::default() };
    assert_eq!(configured_web_ports(&parsed), vec![8443]);
    assert_eq!(local_open_ports(&parsed), vec![8443, 8080]);
}

#[test]
fn sudo_password_prompt_and_enable_low_ports_command_are_safe_and_valid_shell() {
    assert_eq!(
        sudo_password_prompt(&[443, 80], "azbuild@example.org"),
        "cannot open port 80 and 443: server requires sudo. Password for azbuild@example.org: "
    );
    assert_eq!(sudo_password_prompt(&[], "azbuild@example.org"), "server requires sudo. Password for azbuild@example.org: ");

    assert_eq!(enable_low_ports_command(0).unwrap_err().exit, 64);
    assert_eq!(enable_low_ports_command(1024).unwrap_err().exit, 64);
    let cmd = enable_low_ports_command(80).unwrap();
    assert!(cmd.contains("net.ipv4.ip_unprivileged_port_start=80"), "{cmd}");
    assert!(cmd.contains(SYSCTL_PORTS_CONF), "{cmd}");
    assert!(parses(&cmd));

    let script = sudo_stdin_script(&cmd, "dummy-test-pw", "AZPROXY_SUDO_TEST").unwrap();
    assert!(parses(&script));
    let cmd_line = script.lines().nth(1).unwrap();
    assert!(cmd_line.starts_with("sudo -S -p '' sh -c "), "{cmd_line}");
    assert!(!cmd_line.contains("dummy-test-pw"), "password must never appear in argv");
    assert!(script.contains("<<'AZPROXY_SUDO_TEST'\ndummy-test-pw\nAZPROXY_SUDO_TEST\n"), "password must go strictly over stdin");

    for bad in ["", "a\nb", "a\rb", "a\0b", "AZPROXY_SUDO_TEST"] {
        assert_eq!(sudo_stdin_script("true", bad, "AZPROXY_SUDO_TEST").unwrap_err().code, "sudo-password", "{bad:?}");
    }
}

#[test]
fn run_sudo_fixed_redacts_password_and_classifies_auth_failure() {
    let dir = TempDir::new("azproxy-sudo");
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "not a real key").unwrap();
    let target = Target { host: "example.org".to_string(), port: 22, user: "deploy".to_string(), key_path: key, known_hosts: dir.path().join("known_hosts") };

    let bad_pw = Scripted::new(1).answering(vec![output(1, "", "Sorry, try again.\nsudo: 1 incorrect password attempt\n")]);
    let err = run_sudo_fixed(&Remote::new(&bad_pw, target.clone()), "true", "dummy-pw", &mut OsRng, 10, "checking sudo").unwrap_err();
    assert_eq!(err.code, "sudo-failed");
    assert_eq!(err.message, "checking sudo: sudo authentication failed");
    assert!(!err.message.contains("dummy-pw"));

    let echoed = Scripted::new(1).answering(vec![output(1, "", "echoed dummy-pw\n")]);
    let err = run_sudo_fixed(&Remote::new(&echoed, target), "true", "dummy-pw", &mut OsRng, 10, "checking sudo").unwrap_err();
    assert!(!err.message.contains("dummy-pw"), "{}", err.message);
}

#[test]
fn run_with_probe_and_sudo_prompts_and_continues_user_and_system_installs() {
    // User mode + PRIVILEGE=none + public ports -> prompts, runs sysctl via sudo -S -p '', installs cleanly.
    let mut user_replies = vec![
        output(0, &format!("{}PORT_START=1024\n", PROBE_OK.replace("PRIVILEGE=sudo", "PRIVILEGE=none")), ""),
        output(0, "", ""), // sysctl via sudo
    ];
    user_replies.extend(answers("changed").into_iter().skip(1));
    let mut user_bench = bench(user_replies);
    user_bench.args.mode = Some(Mode::User);
    user_bench.args.https_bind = Some("0.0.0.0".to_string());
    let seen_prompt = std::cell::RefCell::new(String::new());
    let prompt_cb = |ports: &[u16], login: &str| {
        *seen_prompt.borrow_mut() = sudo_password_prompt(ports, login);
        Some(zeroize::Zeroizing::new("dummy-user-pw".to_string()))
    };
    let mut notes = Vec::new();
    let installed = run_with_probe_and_sudo(
        &user_bench.ssh,
        &user_bench.home,
        &user_bench.args,
        None,
        &mut |_| true,
        &mut OsRng,
        &mut |event| {
            if let Event::Note(note) = event {
                notes.push(note.clone());
            }
        },
        &mut Vec::new(),
        None,
        Some(&prompt_cb),
    )
    .unwrap();
    assert_eq!(installed.mode, Mode::User);
    assert_eq!(
        *seen_prompt.borrow(),
        "cannot open port 80 and 443: server requires sudo. Password for deploy@example.org: "
    );
    let scripts = user_bench.ssh.scripts();
    assert!(scripts[1].contains("sudo -S -p '' sh -c") && scripts[1].contains("net.ipv4.ip_unprivileged_port_start=80"), "{}", scripts[1]);
    assert!(notes.iter().any(|n| n.contains("enabled privileged port 80 and 443")), "{notes:?}");

    // System mode + PRIVILEGE=none + public ports -> prompts, checks sudo, stages & runs install.sh and check.sh via sudo -S -p ''.
    let mut sys_replies = vec![
        output(0, &PROBE_OK.replace("PRIVILEGE=sudo", "PRIVILEGE=none"), ""),
        output(0, "", ""), // sudo true check
        output(0, "", ""), // stage install.sh
    ];
    sys_replies.push(answers("changed")[1].clone()); // install.sh via sudo
    sys_replies.push(output(0, "", "")); // mkdir check_stage
    sys_replies.push(output(0, "", "")); // stage check.sh
    sys_replies.push(answers("changed")[2].clone()); // check.sh via sudo
    let mut sys_bench = bench(sys_replies);
    sys_bench.args.mode = Some(Mode::System);
    sys_bench.args.https_bind = Some("0.0.0.0".to_string());
    let seen_sys_prompt = std::cell::RefCell::new(String::new());
    let sys_prompt_cb = |ports: &[u16], login: &str| {
        *seen_sys_prompt.borrow_mut() = sudo_password_prompt(ports, login);
        Some(zeroize::Zeroizing::new("dummy-sys-pw".to_string()))
    };
    let installed = run_with_probe_and_sudo(
        &sys_bench.ssh,
        &sys_bench.home,
        &sys_bench.args,
        None,
        &mut |_| true,
        &mut OsRng,
        &mut |_| {},
        &mut Vec::new(),
        None,
        Some(&sys_prompt_cb),
    )
    .unwrap();
    assert_eq!(installed.mode, Mode::System);
    assert_eq!(
        *seen_sys_prompt.borrow(),
        "cannot open port 80 and 443: server requires sudo. Password for deploy@example.org: "
    );
    let scripts = sys_bench.ssh.scripts();
    assert!(scripts[1].contains("sudo -S -p '' sh -c 'true'"), "{}", scripts[1]);
    assert!(scripts[3].contains("sudo -S -p '' sh -c") && scripts[3].contains("install.sh"), "{}", scripts[3]);
    assert!(scripts[6].contains("sudo -S -p '' sh -c") && scripts[6].contains("check.sh"), "{}", scripts[6]);
}
