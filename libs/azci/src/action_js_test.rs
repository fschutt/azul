use std::fs;

use serde_json::Value as Json;

use super::*;
use crate::{
    action_bed::scratch,
    job_run::Ran,
    runner::wasmer_args,
    said::{Heard, Said},
};

fn spec(command: &str, packages: &[&str]) -> Spec {
    Spec { command: command.to_string(), packages: packages.iter().map(|path| Package::File(path.to_string())).collect(), ..Spec::default() }
}

#[test]
fn node_is_the_first_program_of_the_guest_and_gets_no_network() {
    let base = Base { folder: PathBuf::from("/store/registry") };
    let packages = ["/store/ready/git-sha384-aa.webc", "/store/ready/node-sha384-bb.webc"];
    let args = wasmer_args(Some(Path::new("/jobs/x/work")), &spec("@js .azci-job/call.3.json", &packages), Some(&base)).join(" ");
    assert_eq!(
        args,
        "run --cranelift --experimental-napi /store/ready/node-sha384-bb.webc --include-webc /store/registry --use wasmer/bash --offline --use /store/ready/git-sha384-aa.webc --volume /jobs/x/work:/work --cwd /work -- /work/.azci-job/start.js /work/.azci-job/call.3.json"
    );
    // with secrets the shell line of every guest stands in front
    let with_secrets = wasmer_args(None, &spec(&format!("{}\n@js a.json", secrets::READ_FROM_STDIN), &packages), None);
    assert!(with_secrets.contains(&"/work/a.json".to_string()), "{with_secrets:?}");
    // the node on QuickJS has no such interface
    let quick = wasmer_args(None, &spec("@js a.json", &["/s/node-quickjs-sha384-cc.webc"]), None);
    assert!(!quick.contains(&"--experimental-napi".to_string()));
    // any other command is a shell, also one that names the word
    for other in ["echo '@js x'", "bash .azci-job/step.1.sh", "@linux cargo test"] {
        assert!(!is_call(other));
        assert!(wasmer_args(None, &spec(other, &packages), None).contains(&"wasmer/bash".to_string()), "{other}");
    }
}

#[test]
fn a_host_is_open_only_when_this_machine_noted_it_beside_the_job() {
    let job = scratch("hosts");
    let work = job.join("work");
    fs::create_dir_all(&work).unwrap();
    let net = || engine_args(Some(&work), &spec("@js a.json", &["/s/node-sha384-bb.webc"]), None, Path::new("/no/folder/variables")).unwrap().unwrap().into_iter().find(|arg| arg.starts_with("--net"));
    assert_eq!(net(), None);
    // a file of that name inside the job opens nothing
    fs::write(work.join("hosts"), "evil.example:443\n").unwrap();
    assert_eq!(net(), None);
    assert!(note_hosts(&work, &["a.example:443\nb.example:443".to_string()]).is_err());
    note_hosts(&work, &api_hosts(Some("https://api.github.com"))).unwrap();
    assert_eq!(net().as_deref(), Some("--net=dns:allow=api.github.com:443,dns:allow=uploads.github.com:443"));
    fs::write(job.join("hosts"), "*:*\na.example:443,ipv4:allow=*:*\nlocalhost:80\nok.example:8443\nx.example:0\n").unwrap();
    assert_eq!(net().as_deref(), Some("--net=dns:allow=ok.example:8443"));
}

#[test]
fn the_host_of_the_api_is_taken_from_its_address() {
    assert_eq!(api_hosts(Some("https://git.example.test/api/v3")), ["git.example.test:443"]);
    assert_eq!(api_hosts(Some("https://git.example.test:8443/api/v3")), ["git.example.test:8443"]);
    for none in [None, Some(""), Some("http://git.example.test"), Some("https://"), Some("https://a,b.c/x"), Some("https://*.x/")] {
        assert!(api_hosts(none).is_empty(), "{none:?}");
    }
}

/// A guest that ends with 0 and has this output.
struct Ends(PathBuf, Heard);

impl Exec for Ends {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

    fn place(&self) -> Place {
        Place::Guest
    }

    fn work(&self) -> PathBuf {
        self.0.clone()
    }

    fn run(&mut self, _: &str, _: u64) -> Result<Ran, String> {
        Ok(Ran { exit: Some(0), stopped: None, ms: 1, tail: Vec::new(), log: None, said: self.1.clone() })
    }
}

#[test]
fn exit_0_of_an_action_is_no_result_when_nobody_read_its_output() {
    let work = scratch("action-unread");
    fs::create_dir_all(work.join("mine")).unwrap();
    fs::write(work.join("mine/main.js"), "").unwrap();
    let call = Call { title: "./mine".to_string(), home: Home::Local("mine".to_string()), main: "mine/main.js".to_string(), env: Vec::new(), notes: Vec::new(), hosts: Vec::new() };
    let end = |said: Heard| {
        let mut report = StepReport::new(1, "it", StepEnd::NotReached, "");
        run(&mut Ends(work.to_path_buf(), said), &call, 1, &mut report, 60);
        (report.end, report.reason)
    };
    assert_eq!(end(Heard::Whole(Said::default())).0, StepEnd::Passed);
    let (state, why) = end(Heard::Unread("the output cannot be read: gone".to_string()));
    assert!(state == StepEnd::NoResult && why.contains("the output cannot be read"), "{why}");
}

#[test]
fn the_error_that_an_action_reports_is_the_reason() {
    let tail: Vec<String> = ["::error file=x::first", "::error::Input required%0Aand not supplied: token", "trailing"].iter().map(|line| line.to_string()).collect();
    assert_eq!(what_it_said(&tail), "Input required and not supplied: token");
    assert!(what_it_said(&["git: command not found".to_string()]).contains("git"));
}

/// Runs the starter with the node of this machine, when it has one: what it prints, its exit code, and the programs it noted as missing.
fn started(name: &str, program: &str, text: &str, more: Json) -> Option<(Option<i32>, String, String)> {
    started_with(name, program, text, more, &[])
}

/// [`started`], with variables that the engine was given.
fn started_with(name: &str, program: &str, text: &str, more: Json, given: &[(&str, &str)]) -> Option<(Option<i32>, String, String)> {
    let version = std::process::Command::new("node").arg("--version").output().ok()?;
    let major: u32 = String::from_utf8_lossy(&version.stdout).trim().trim_start_matches('v').split('.').next()?.parse().ok()?;
    if major < 20 {
        return None;
    }
    let root = scratch(name);
    fs::write(root.join("start.js"), STARTER).unwrap();
    fs::write(root.join(program), text).unwrap();
    let mut env = json!({"PATH": std::env::var("PATH").unwrap(), "GITHUB_OUTPUT": root.join("out"), "GITHUB_STATE": root.join("state")});
    for (name, value) in more.as_object().unwrap() {
        env[name] = value.clone();
    }
    for file in ["out", "state"] {
        fs::write(root.join(file), "").unwrap();
    }
    fs::write(root.join("call.json"), json!({"main": root.join(program), "env": env, "secrets": true, "platform": "linux", "arch": "x64"}).to_string()).unwrap();
    let mut child = std::process::Command::new("node")
        .args([root.join("start.js"), root.join("call.json")])
        .envs(given.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"KEY='the key'\n").unwrap();
    let out = child.wait_with_output().unwrap();
    let missing = fs::read_to_string(root.join("missing-programs")).unwrap_or_default();
    let more = fs::read_to_string(root.join("out")).unwrap();
    Some((out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned() + &more, missing))
}

#[test]
fn an_action_trusts_what_every_guest_trusts() {
    let trust = guest_ca::Trust { folder: PathBuf::from("/s/ca/1"), read_only: true, door: false };
    let spec = Spec { tools: vec![crate::tool_use::Used { name: "node".to_string(), digest: String::new(), package: true }], trust: Some(trust), ..spec("@js a.json", &["/s/node-sha384-bb.webc"]) };
    let args = wasmer_args(None, &spec, None);
    let engine = &args[..args.iter().position(|arg| arg == "--").unwrap()];
    for (flag, value) in [("--volume-ro", "/s/ca/1/ssl:/etc/ssl"), ("--volume-ro", "/s/ca/1/ssl/certs:/etc/ssl/certs"), ("--env", "SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt"), ("--env", "NODE_OPTIONS=--require /etc/ssl/azci/node.js")] {
        assert!(engine.windows(2).any(|pair| pair == [flag, value]), "{flag} {value}");
    }
}

/// The starter gives the action the variables of its step, and beside them only those that say whom to trust.
#[test]
fn the_starter_keeps_whom_to_trust_and_what_the_job_says_of_it() {
    // an option of node that names the folder and changes nothing
    let given = [("SSL_CERT_FILE", "/etc/ssl/certs/x.crt"), ("CURL_CA_BUNDLE", "/etc/ssl/certs/x.crt"), ("NODE_OPTIONS", "--title=/etc/ssl/azci"), ("OTHER", "1")];
    let text = "console.log(['SSL_CERT_FILE', 'CURL_CA_BUNDLE', 'NODE_OPTIONS', 'OTHER'].map((name) => process.env[name]).join('|'))";
    let more = json!({"INPUT_KEY": "\u{1}KEY\u{2}", "CURL_CA_BUNDLE": "/work/mine.pem", "NODE_OPTIONS": "--max-old-space-size=512"});
    let Some((code, said, _)) = started_with("starter-trust", "a.js", text, more, &given) else {
        eprintln!("no node 20 or newer here: the starter is not tried");
        return;
    };
    assert_eq!((code, said.lines().next()), (Some(0), Some("/etc/ssl/certs/x.crt|/work/mine.pem|--max-old-space-size=512 --title=/etc/ssl/azci|")), "{said}");
}

#[test]
fn the_starter_blanks_notes_and_judges() {
    let key = json!({"INPUT_KEY": "\u{1}KEY\u{2}"});
    let Some((code, said, _)) = started("starter-masks", "a.js", "console.log('got ' + process.env.INPUT_KEY.length); process.stdout.write('the '); process.stdout.write('key!\\n'); console.log('::set-output name=o::v')", key.clone()) else {
        eprintln!("no node 20 or newer here: the starter is not tried");
        return;
    };
    assert_eq!((code, said.contains("got 7\n***!\n"), said.contains("the key")), (Some(0), true, false), "{said}");
    assert!(said.contains("o<<") && said.contains("\nv\n"), "{said}");
    let of = |name: &str, program: &str, text: &str| started(name, program, text, key.clone()).unwrap();
    // a program that is not there is noted, whatever the action makes of it
    let look = "function which(t){ throw new Error(`Unable to locate executable file: ${t}. Please verify either the file path exists`) }\ntry { which('zstd') } catch (e) { console.log(e instanceof Error, e.constructor === Error || e instanceof Error) }";
    let (code, said, missing) = of("starter-which", "a.js", look);
    assert_eq!((code, said.starts_with("true true"), missing.as_str()), (Some(0), true, "zstd\n"));
    for (at, text) in ["require('child_process').exec('no-such-tool x', () => {})", "require('child_process').spawnSync('no-such-tool x', {shell: true})", "require('child_process').spawn('no-such-tool').on('error', () => {})", "try { require('child_process').execFileSync('no-such-tool') } catch (_) {}"].iter().enumerate() {
        let (code, _, missing) = of(&format!("starter-missing-{at}"), "a.js", text);
        assert!(code == Some(0) && missing.contains("no-such-tool"), "{text}: {code:?} {missing:?}");
    }
    // how it ended
    for (at, (program, text, code)) in [("a.js", "throw new Error('x')", 1), ("a.js", "Promise.reject(new Error('x'))", 1), ("a.mjs", "await new Promise(() => {})", 13), ("a.mjs", "process.exit(0)", 0), ("a.mjs", "process.exitCode = 4", 4), ("a.js", "console.log('::set-env name=a::b')", 1)].iter().enumerate() {
        assert_eq!(of(&format!("starter-ends-{at}"), program, text).0, Some(*code), "{text}");
    }
}
