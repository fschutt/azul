use std::{
    io::Write as _,
    process::{Command, Stdio},
};

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    home::Home,
    install::{run as install, InstallArgs},
    scripted::{output, Scripted},
};

const PROBE: &str = "KERNEL=Linux\nARCH=x86_64\nPRIVILEGE=root\nSYSTEMD=1\nINSTALLED=\nSTAGE=ok\n";
const TRIPLE: &str = "x86_64-unknown-linux-musl";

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
fn parses(script: &str) {
    let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
}

/// A folder with the programs of the runner for an x86_64 server and `tools` packages.
fn folder(dir: &TempDir, tools: &[&str]) -> PathBuf {
    let folder = dir.path().join("runner");
    std::fs::create_dir_all(folder.join("tools")).unwrap();
    std::fs::write(folder.join(format!("azrun-{TRIPLE}")), elf(0x3e)).unwrap();
    std::fs::write(folder.join(format!("wasmer-{TRIPLE}")), elf(0x3e)).unwrap();
    for name in tools {
        std::fs::write(folder.join("tools").join(name), format!("package {name}")).unwrap();
    }
    folder
}

#[test]
fn the_files_of_the_runner_are_named_for_the_cpu_and_a_missing_one_says_how_to_get_it() {
    let dir = TempDir::new("app-install");
    let none = find_files(None, TRIPLE).unwrap_err();
    assert!(none.code == "no-runner-files" && none.message.contains("--runner-files DIR") && none.message.contains(&format!("azrun-{TRIPLE}")), "{}", none.message);

    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let no_azrun = find_files(Some(&empty), TRIPLE).unwrap_err();
    assert!(no_azrun.message.contains(&format!("there is no azrun-{TRIPLE}")) && no_azrun.message.contains("cargo build --release"), "{}", no_azrun.message);

    let full = folder(&dir, &["b", "a"]);
    std::fs::remove_file(full.join(format!("wasmer-{TRIPLE}"))).unwrap();
    assert!(find_files(Some(&full), TRIPLE).unwrap_err().message.contains(&format!("there is no wasmer-{TRIPLE}")));

    std::fs::write(full.join(format!("wasmer-{TRIPLE}")), elf(0x3e)).unwrap();
    let found = find_files(Some(&full), TRIPLE).unwrap();
    assert_eq!(found.azrun, full.join(format!("azrun-{TRIPLE}")));
    assert_eq!(found.tools, vec![full.join("tools").join("a"), full.join("tools").join("b")], "the packages are taken in the order of their names");

    for number in 0..=TOOLS_MAX {
        std::fs::write(full.join("tools").join(format!("p{number:02}")), "x").unwrap();
    }
    assert_eq!(find_files(Some(&full), TRIPLE).unwrap_err().code, "too-many-tools");
}

#[test]
fn the_script_of_the_runner_parses_and_names_the_user_the_unit_the_group_and_the_packages() {
    let default = Instance::default();
    let names = Names::new(None).unwrap();
    let tools = vec!["ab".repeat(32), "cd".repeat(32)];
    let script = runner_script("/tmp/stage", &"11".repeat(32), &"22".repeat(32), &tools, &default, &names);
    parses(&script);
    for line in [
        "STAGE='/tmp/stage'",
        &format!("WANT_AZRUN='{}'", "11".repeat(32)),
        &format!("WANT_ENGINE='{}'", "22".repeat(32)),
        "BIN=/usr/local/bin/azrun",
        "ENGINE=/usr/local/lib/azrun/wasmer",
        "RHOME=/var/lib/azrun",
        "UNIT=/etc/systemd/system/azrun.service",
        "DROPIN_DIR=/etc/systemd/system/azproxy.service.d",
        "useradd --system --user-group --home-dir \"$RHOME\" --no-create-home --shell /usr/sbin/nologin azrun",
        "print-unit --engine \"$ENGINE\"",
        "SupplementaryGroups=%s\\n' azrun",
        &format!("for H in {} {}; do", tools[0], tools[1]),
        "AZ-ERROR=checksum",
        "AZ-ERROR=binary-does-not-run",
        "AZ-ERROR=link",
        "systemctl restart azproxy.service",
        "SOCKET=present",
    ] {
        assert!(script.contains(line), "{line}\n{script}");
    }

    let blog = Instance::new(Some("blog")).unwrap();
    let blog_names = Names::new(Some("blog")).unwrap();
    let bare = runner_script("/tmp/stage", &"11".repeat(32), &"22".repeat(32), &[], &blog, &blog_names);
    parses(&bare);
    for line in ["RHOME=/var/lib/azrun-blog", "UNIT=/etc/systemd/system/azrun-blog.service", "DROPIN_DIR=/etc/systemd/system/azproxy-blog.service.d", "print-unit --instance blog --engine \"$ENGINE\"", "/run/azrun-blog/azrun.sock"] {
        assert!(bare.contains(line), "{line}\n{bare}");
    }
    assert!(!bare.contains("for H in"), "a server with no package has no loop for them");
}

struct Bench {
    _dir: TempDir,
    home: Home,
    ssh: Scripted,
    args: InstallArgs,
}

fn bench(runner_answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, tools: &[&str]) -> Bench {
    let dir = TempDir::new("app-install");
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "not a real key").unwrap();
    let binary = dir.path().join("azproxy");
    std::fs::write(&binary, elf(0x3e)).unwrap();
    let files = folder(&dir, tools);
    let mut answers = vec![
        output(0, PROBE, ""),
        output(0, &format!("BRIDGE_PUBLIC={}\nVERSION=azproxy 0.1.0\nAZ-STATE=changed\n", "ab".repeat(32)), ""),
        output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\n", ""),
        output(0, PROBE, ""),
    ];
    answers.extend(runner_answers);
    let ssh = Scripted::new(1).answering(answers);
    let args = InstallArgs { ssh: "deploy@example.org".to_string(), key, binary: Some(binary), host_key: Some(ssh.key.fingerprint.clone()), runner: true, runner_files: Some(files), ..InstallArgs::default() };
    Bench { home: Home::new(dir.path().join("home")), _dir: dir, ssh, args }
}

fn go(bench: &Bench) -> (Result<crate::install::Installed, Failure>, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = install(&bench.ssh, &bench.home, &bench.args, None, &mut |_| false, &mut OsRng, &mut out, &mut err);
    (result, String::from_utf8(err).unwrap())
}

#[test]
fn install_with_a_runner_copies_the_programs_and_the_packages_and_says_the_runner_listens() {
    let good = output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let bench = bench(vec![good], &["one", "two"]);
    let (result, progress) = go(&bench);
    result.unwrap();
    let copies = bench.ssh.copies.lock().unwrap().clone();
    let names: Vec<&str> = copies.iter().map(|(_, remote)| remote.rsplit('/').next().unwrap()).collect();
    assert_eq!(names, vec!["azproxy", "azrun", "wasmer", "tool-1", "tool-2"], "{copies:?}");
    assert!(copies[1].0.ends_with(&format!("azrun-{TRIPLE}")) && copies[3].0.ends_with("tools/one") && copies[4].0.ends_with("tools/two"), "{copies:?}");
    let scripts = bench.ssh.scripts.lock().unwrap().clone();
    assert_eq!(scripts.len(), 5, "connect, install, check, a folder for the runner, the runner");
    assert!(scripts[4].contains("SupplementaryGroups") && scripts[4].contains("for H in "), "{}", scripts[4]);
    assert!(progress.contains("the app runner: copying azrun, the engine and 2 packages to the server"), "{progress}");
    assert!(progress.contains("the app runner is active (azrun 0.1.0) and listens on /run/azrun/azrun.sock: sites of the kind wasix can be deployed"), "{progress}");
}

#[test]
fn a_runner_that_is_not_active_or_has_no_socket_fails_with_its_log() {
    let bad = output(0, "SOCKET=none\nRUNNER=failed\nPROXY=active\nLOG=azrun: the engine is not a file\nLOG=exit 1\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let bench = bench(vec![bad], &[]);
    let failure = go(&bench).0.unwrap_err();
    assert_eq!(failure.code, "runner-not-running");
    assert!(failure.message.contains("azrun.service is \"failed\", its socket is not there") && failure.message.contains("azproxy.service is \"active\""), "{}", failure.message);
    assert!(failure.message.ends_with("Its log:\nazrun: the engine is not a file\nexit 1"), "{}", failure.message);
}

#[test]
fn a_runner_program_for_another_cpu_is_refused_before_it_is_copied() {
    let bench = bench(Vec::new(), &[]);
    let folder = bench.args.runner_files.clone().unwrap();
    std::fs::write(folder.join(format!("wasmer-{TRIPLE}")), elf(0xb7)).unwrap();
    let failure = go(&bench).0.unwrap_err();
    assert_eq!(failure.code, "wrong-cpu");
    assert!(failure.message.contains("is built for aarch64 and the server is x86_64"), "{}", failure.message);
    let copies = bench.ssh.copies.lock().unwrap().clone();
    assert_eq!(copies.len(), 1, "only the program of the proxy was copied: {copies:?}");
}

#[test]
fn an_install_without_the_flag_has_no_runner_step() {
    let mut bench = bench(Vec::new(), &[]);
    bench.args.runner = false;
    let (result, progress) = go(&bench);
    result.unwrap();
    assert!(!progress.contains("the app runner"), "{progress}");
    assert_eq!(bench.ssh.scripts.lock().unwrap().len(), 3);
}
