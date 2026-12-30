use std::{
    path::PathBuf,
    sync::{
        atomic::AtomicBool,
        Mutex,
    },
};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    cli,
    clock::Clock,
    config::Config,
    deploykey::{
        bed::{live_on, roomy, Bed, NOW},
        list::May,
        take,
    },
    fixtures::HOST,
    http::parse,
    store::Store,
};

const JSON: &str = "{\n  \"format\": 3,\n  \"site\": { \"name\": \"Docs\", \"hosts\": [\"site.example.org\"], \"kind\": \"static\" },\n  \"headers\": [{ \"match\": \"/*\", \"set\": { \"Content-Security-Policy\": \"default-src 'self'; form-action 'self'\" } }]\n}\n";

fn folder(bed: &Bed, front: &str) -> PathBuf {
    let folder = bed.dir.path().join("docs");
    fs::create_dir_all(folder.join("public")).unwrap();
    fs::write(folder.join("azproxy.json"), JSON).unwrap();
    fs::write(folder.join("index.html"), front).unwrap();
    folder
}

struct NoOpener;

impl azdrive_cli::upload::Opener for NoOpener {
    fn open(&self, _link: &azdrive_cli::link::DriveLink, _credentials: azul_storage::Credentials, _resume: &Path) -> Result<Box<dyn azdrive_cli::upload::Handle>, String> {
        Err("link-bad:config".to_string())
    }
}

/// The proxy of the bed as `azproxy serve` runs it, for as long as `run` takes.
fn served(proxies: &[&Store], run: &dyn Fn(&[SocketAddr])) {
    let stop = AtomicBool::new(false);
    let clock: Clock = Arc::new(|| NOW);
    std::thread::scope(|scope| {
        let (mut addresses, mut servers) = (Vec::new(), Vec::new());
        for proxy in proxies {
            let (stop, clock) = (&stop, &clock);
            let (address, server) = azul_testroom::on_free_port(|port| {
                let config = Config { root: proxy.root().to_path_buf(), port, ..Config::default() };
                let root = (*proxy).clone();
                let server = scope.spawn(move || {
                    let links = crate::link_sim::LinkSim::new();
                    let log = Mutex::new(Vec::new());
                    crate::serve::serve(&crate::store::rooms::NetworkRoom::of_test(&root), &config, &roomy(), &NoOpener, &*links, clock, stop, &mut |line| log.lock().unwrap().push(line.to_string()))
                });
                let address = SocketAddr::from(([127, 0, 0, 1], port));
                let until = std::time::Instant::now() + Duration::from_secs(20);
                // It ends by itself when another test has the port by now: then the next port is tried.
                while !server.is_finished() {
                    if TcpStream::connect(address).is_ok() && get(address, "/", "").0 == 200 {
                        return Ok((address, server));
                    }
                    if std::time::Instant::now() > until {
                        // The scope waits for its threads: without this word the test would hang here and not fail.
                        stop.store(true, std::sync::atomic::Ordering::SeqCst);
                        panic!("the proxy does not answer");
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(format!("the proxy ended on port {port}: {:?}", server.join().unwrap().err()))
            });
            addresses.push(address);
            servers.push(server);
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&addresses)));
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let ends: Vec<_> = servers.into_iter().map(|server| server.join().unwrap()).collect();
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
        for end in ends {
            end.unwrap();
        }
    });
}

fn get(address: SocketAddr, path: &str, cookie: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let cookie = if cookie.is_empty() { String::new() } else { format!("Cookie: {cookie}\r\n") };
    let _ = stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{cookie}Connection: close\r\n\r\n").as_bytes());
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    (text.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0), text)
}

fn azproxy(bed: &Bed, line: &[&str], vars: &[(&str, &str)]) -> (i32, String, String) {
    let words: Vec<String> = line.iter().map(|word| (*word).to_string()).collect();
    let vars = cli::Vars::new(vars.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect());
    let env = Env { home: Some(bed.dir.path().join("ci")), now: NOW, vars, ..Env::default() };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::run(&words, &env, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[test]
fn a_job_with_a_key_deploys_a_folder_and_makes_a_preview() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = folder(&bed, "<h1>from the job</h1>");
    let docs = docs.to_str().unwrap();
    served(&[&bed.proxy], &|addresses| {
        let at = format!("http://{}", addresses[0]);
        let vars = [("AZPAGES_KEY", secret.as_str()), ("GITHUB_SHA", "0123abcd")];
        let (code, out, err) = azproxy(&bed, &["deploy", docs, "--key-env", "AZPAGES_KEY", "--at", &at, "--json"], &vars);
        assert_eq!(code, 0, "{out}{err}");
        let said: Value = serde_json::from_str(&out).unwrap();
        assert_eq!((said["did"].as_str(), said["version"].as_u64(), said["site"].as_str(), said["link"].is_null()), (Some("live"), Some(2), Some(HOST), true), "{said}");
        assert!(get(addresses[0], "/", "").1.contains("from the job"));
        assert_eq!(take::uses(&bed.site).last().unwrap().commit, "0123abcd");
        folder(&bed, "<h1>only a look</h1>");
        let (code, out, err) = azproxy(&bed, &["deploy", docs, "--key-env", "AZPAGES_KEY", "--at", &at, "--preview", "--minutes", "60", "--public-code", "0a1b2c3d"], &vars);
        assert_eq!(code, 0, "{out}{err}");
        let link = out.lines().find(|line| line.starts_with("https://")).unwrap_or_else(|| panic!("{out}"));
        let token = link.rsplit_once("azp-preview=").unwrap().1;
        // The listener has it within a second.
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while !get(addresses[0], "/", &format!("azp-preview={token}")).1.contains("only a look") {
            assert!(std::time::Instant::now() < until, "the preview is not shown");
            std::thread::sleep(Duration::from_millis(100));
        }
        // Nothing of it stays in the browser when it is over, and it gets no script that could.
        let shown = get(addresses[0], "/", &format!("azp-preview={token}")).1;
        assert!(shown.contains("Cache-Control: no-store") && shown.matches("Cache-Control").count() == 1, "{shown}");
        assert_eq!(get(addresses[0], "/", &format!("azp-preview={token}\r\nService-Worker: script")).0, 404);
        assert_eq!(get(addresses[0], "/", "a=b\r\nService-Worker: script").0, 200, "the site itself may have one");
        let live = get(addresses[0], "/", "").1;
        assert!(live.contains("from the job") && !live.contains("only a look"), "{live}");
        assert!(!format!("{out}{err}").contains(&secret), "the key is in no line");
    });
    assert_eq!(live_on(&bed.site), 2);
    assert!(fs::read_dir(bed.dir.path().join("ci/uploads")).unwrap().next().is_none(), "the package is gone");
    assert!(!bed.dir.path().join("ci/owner.key").exists(), "no owner key is made on the computer of a job");
}

/// Only the owner can say that every visitor may read the PHP of the site, and a job carries that word and no other one.
#[test]
fn the_php_of_a_job_runs_in_the_browser_only_with_the_code_of_the_owner() {
    let without = Php::OnTheServer.request(&[]);
    assert!(matches!(without.runtime, packager::Runtime::NobodyToAsk) && without.agreed.is_none());
    let with = Php::InTheBrowser { code: "0a1b2c3d", runtime: packager::Runtime::Folder(PathBuf::from("/php")) };
    let with = with.request(&[]);
    assert!(matches!(with.runtime, packager::Runtime::Folder(_)) && with.agreed == Some("0a1b2c3d"));
}

#[test]
fn a_job_deploys_a_project_that_has_no_site_file_for_the_site_of_its_key() {
    // The owner's version has no rule of what a page may load, as the file that is written for the project has none: a key asks for nothing new.
    let bed = Bed::empty();
    bed.owner_puts(1, "");
    let secret = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = bed.dir.path().join("docs");
    fs::create_dir_all(docs.join("site")).unwrap();
    fs::write(docs.join("mkdocs.yml"), "site_name: Docs\n").unwrap();
    fs::write(docs.join("site/index.html"), "<h1>from mkdocs</h1>").unwrap();
    served(&[&bed.proxy], &|addresses| {
        let at = format!("http://{}", addresses[0]);
        let (code, out, err) = azproxy(&bed, &["deploy", docs.to_str().unwrap(), "--key-env", "KEY", "--at", &at], &[("KEY", secret.as_str())]);
        assert_eq!(code, 0, "{out}{err}");
        assert!(err.contains("MkDocs, the pages are in site"), "{err}");
        assert!(get(addresses[0], "/", "").1.contains("from mkdocs"));
    });
    assert!(fs::read_to_string(docs.join("azproxy.json")).unwrap().contains(HOST));
}

#[test]
fn a_job_without_a_right_or_with_an_old_key_is_told_in_words() {
    let bed = Bed::new();
    let previews = bed.key("previews", May::Preview).to_text().to_string();
    let unknown = Secret::generate(HOST, &mut OsRng).unwrap().to_text().to_string();
    let docs = folder(&bed, "<h1>x</h1>");
    let docs = docs.to_str().unwrap();
    served(&[&bed.proxy], &|addresses| {
        let at = format!("http://{}", addresses[0]);
        let (code, _, err) = azproxy(&bed, &["deploy", docs, "--key-env", "KEY", "--at", &at, "--ask"], &[("KEY", &previews)]);
        assert!(code == exit::REFUSED && err.contains("may preview, not ask"), "{err}");
        let (code, _, err) = azproxy(&bed, &["deploy", docs, "--key-env", "KEY", "--at", &at], &[("KEY", &unknown)]);
        assert!(code == exit::REFUSED && err.contains("does not take this deploy key"), "{err}");
        // A program reads why by the code.
        let short = bed.key_with(crate::deploykey::owner::Wish { days: 1, ..crate::deploykey::owner::Wish::new("short", May::Live) }).to_text().to_string();
        for (key, more, word) in [(&unknown, vec![], "deploy-unknown"), (&previews, vec!["--ask"], "deploy-may-not"), (&previews, vec!["--site", "other.example.org"], "deploy-other-site"), (&short, vec![], "live")] {
            let line: Vec<&str> = ["deploy", docs, "--key-env", "KEY", "--at", &at, "--json"].into_iter().chain(more).collect();
            let (code, out, _) = azproxy(&bed, &line, &[("KEY", key)]);
            let said: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
            assert_eq!(said.get("error").or_else(|| said.get("did")).and_then(Value::as_str), Some(word), "{out}");
            assert_eq!(code, if word == "live" { exit::OK } else { exit::REFUSED });
        }
    });
    let (code, _, err) = azproxy(&bed, &["deploy", docs, "--key-env", "KEY", "--at", "http://127.0.0.1:9"], &[("KEY", &previews)]);
    assert!(code == exit::TRY_LATER && err.contains("nothing answers"), "{err}");
}

#[test]
fn the_words_of_the_command_are_checked_before_anything_is_sent() {
    let bed = Bed::new();
    let key = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = folder(&bed, "<h1>x</h1>");
    let docs = docs.to_str().unwrap();
    let vars = [("KEY", key.as_str())];
    for (line, word) in [
        (vec!["deploy", docs, "--key-env", "NOPE"], "NOPE is not set"),
        (vec!["deploy", docs, "--key-env", key.as_str()], "the history of your shell"),
        (vec!["deploy", docs, "--key-file", key.as_str()], "the history of your shell"),
        (vec!["deploy", docs, "--key-env", "KEY", "--key-stdin"], "one way"),
        (vec!["deploy", docs, "--key-env", "KEY", "--network", "main"], "--network"),
        (vec!["deploy", docs, "--key-env", "KEY", "--percent", "10"], "--percent"),
        (vec!["deploy", docs, "--key-env", "KEY", "--preview", "--ask"], "not both"),
        (vec!["deploy", docs, "--key-env", "KEY", "--minutes", "0"], "--minutes"),
        (vec!["deploy", docs, "--key-env", "KEY", "--at", "http://203.0.113.1:80"], "plain HTTP"),
        (vec!["deploy", docs, "--key-env", "KEY", "--at", "example.org"], "--at"),
        (vec!["deploy", docs, "--key-env", "KEY", "--commit", "a b"], "--commit"),
        (vec!["deploy", "/nowhere", "--key-env", "KEY"], "is no folder"),
        (vec!["deploy", docs, "--preview"], "goes with a deploy key"),
    ] {
        let (code, out, err) = azproxy(&bed, &line, &vars);
        assert!(code == exit::USAGE && err.contains(word), "{line:?}: {out}{err}");
        assert!(word == "the history of your shell" || !err.contains(&key), "{err}");
    }
}

#[test]
fn an_answer_is_read_whole_or_not_at_all() {
    let answer = |text: &str| parse_answer(text.as_bytes());
    assert_eq!(answer("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"), Some((200, b"{}".to_vec())));
    assert_eq!(answer("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{} and more"), Some((200, b"{}".to_vec())));
    for bad in ["", "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n{}", "HTTP/1.1 200 OK\r\n\r\n{}", "SSH-2.0-x\r\n\r\n", "HTTP/1.1 abc\r\nContent-Length: 0\r\n\r\n"] {
        assert_eq!(answer(bad), None, "{bad:?}");
    }
    // What a server says is shown, so it is made safe to show.
    let no = understood(Ok((403, "{\"error\":\"x\",\"message\":\"a\\u202eb\"}".as_bytes().to_vec()))).unwrap_err();
    assert!(!no.message.contains('\u{202e}'), "{no:?}");
    assert!(parse(b"GET / HTTP/1.1\r\nHost: a.example").is_ok());
}

#[test]
fn an_address_is_read_in_every_form() {
    let at = |text: &str| At::parse(text).map(|at| (at.address.to_string(), at.plain));
    assert_eq!(at("203.0.113.1").unwrap(), ("203.0.113.1:443".to_string(), false));
    assert_eq!(at("203.0.113.1:8443").unwrap(), ("203.0.113.1:8443".to_string(), false));
    assert_eq!(at("https://[2001:db8::1]/").unwrap(), ("[2001:db8::1]:443".to_string(), false));
    assert_eq!(at("2001:db8::1").unwrap(), ("[2001:db8::1]:443".to_string(), false));
    assert_eq!(at("http://[::1]:8080").unwrap(), ("[::1]:8080".to_string(), true));
    assert!(at("http://10.0.0.1").is_err() && at("").is_err() && at("shop.example.org").is_err());
}

#[test]
fn the_certificate_is_checked_for_the_name_of_the_site_whatever_address_is_asked() {
    use crate::{
        pki,
        server::{Mode, Server, Shared},
        sites::Sites,
        tls::{self, Certificates, Policy},
    };
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let docs = folder(&bed, "<h1>over https</h1>");
    let good = pki::make(&[HOST], pki::LONG, 1);
    let other = pki::make(&["other.example.org"], pki::LONG, 1);
    let run = |shown: &pki::Pki, trusted: &pki::Pki| {
        let certificates = Arc::new(Certificates::new());
        certificates.set(HOST, tls::load(&shown.chain_pem, &shown.key_pem, &roomy(), Policy::Hybrid, NOW).unwrap());
        let sites = Arc::new(Sites::new());
        let live = crate::site::Site::load(&bed.site.current().unwrap().unwrap()).unwrap();
        sites.add(HOST, Arc::new(Shared::new(Some(live))));
        sites.uploads().open(bed.proxy.clone());
        let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
        let server = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config, certificates }, sites, roomy(), Arc::new(|| NOW)).unwrap();
        let (address, stop) = (server.addr(), server.stop_handle());
        let thread = std::thread::spawn(move || server.run());
        let mut roots = RootCertStore::empty();
        roots.add(rustls::pki_types::CertificateDer::from(trusted.ca_der.clone())).unwrap();
        let job = Job { secret: &secret, folder: &docs, what: None, minutes: 60, commit: String::new(), servers: vec![At { address, plain: false }], roots: Arc::new(roots), allow: &[], secret_ok: &[], php: Php::OnTheServer, limits: &roomy(), now: NOW };
        let sent = job.send(&crate::home::Home::new(bed.dir.path().join("ci")), &mut OsRng);
        stop.stop();
        let _ = thread.join();
        sent
    };
    let sent = run(&good, &good).unwrap();
    assert_eq!((sent.did, sent.version, live_on(&bed.site)), (Done::Live, 2, 2));
    // The listener of this test runs without `azproxy serve`, which tells what visitors get. So the version is taken, and nobody is said to get it.
    assert!(matches!(sent.servers.rows(), [(_, outcome::Answer::Partly { did: Done::Live, left })] if matches!(&left[..], [Left::Undone(reason)] if reason.why == Cause::NoServer)), "{:?}", sent.servers);
    // The certificate of another name, and one of an authority that nobody trusts.
    assert_eq!(run(&other, &other).unwrap_err().code, "deploy-connection");
    assert_eq!(run(&good, &pki::make(&[HOST], pki::LONG, 40)).unwrap_err().code, "deploy-connection");
    assert_eq!(live_on(&bed.site), 2);
}

fn said(answers: &[(May, u64, u8)]) -> Vec<(At, Answer)> {
    answers.iter().enumerate().map(|(at, (may, next, site))| (At { address: SocketAddr::from(([203, 0, 113, at as u8], 443)), plain: false }, Answer { server: format!("{at:032x}"), may: *may, next: *next, site_id: [*site; 16] })).collect()
}

/// A server with an IPv4 and an IPv6 address is asked at both, and is one server.
#[test]
fn two_addresses_of_one_server_are_one_row_and_one_upload() {
    let at = |last: u8| At { address: SocketAddr::from(([203, 0, 113, last], 443)), plain: false };
    let six = |last: u16| At { address: SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, last], 443)), plain: false };
    let answer = |server: u8, next: u64| Answer { server: format!("{server:032x}"), may: May::Live, next, site_id: [1; 16] };
    let one = by_server(vec![(at(1), answer(1, 7)), (six(1), answer(1, 7)), (at(3), answer(2, 7)), (six(3), answer(2, 7))]);
    assert_eq!(one.iter().map(|(at, _)| at.clone()).collect::<Vec<_>>(), [at(1), at(3)]);
    // One that was taken over repeats every word of the other one: that one gets its upload all the same.
    assert_eq!(by_server(vec![(at(1), answer(1, 7)), (at(2), answer(1, 7)), (six(2), answer(1, 7))]).len(), 2);
    // One that was taken over says that it is the other one, and something else: it does not take its vote.
    let two = by_server(vec![(at(1), answer(1, 90_000)), (at(2), answer(1, 7))]);
    assert_eq!(two.len(), 2);
    assert!(agree(two).is_err());
}

/// The ticket is not sent to the server a second time, and the job is green.
#[test]
fn a_server_that_is_named_twice_gets_one_upload() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = folder(&bed, "<h1>two ways</h1>");
    served(&[&bed.proxy], &|addresses| {
        let at = format!("http://{}", addresses[0]);
        let (code, out, err) = azproxy(&bed, &["deploy", docs.to_str().unwrap(), "--key-env", "KEY", "--at", &at, "--at", &at, "--json"], &[("KEY", &secret)]);
        let said: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!((code, said["servers"].as_array().map(Vec::len), said["did"].as_str()), (0, Some(1), Some("live")), "{out}{err}");
    });
    assert_eq!((live_on(&bed.site), take::uses(&bed.site).len()), (2, 1));
}

#[test]
fn one_server_that_was_taken_over_decides_nothing_wherever_it_stands() {
    // It stands first and says: another site; a smaller right; another number.
    for lie in [(May::Live, 7, 9), (May::Preview, 7, 1), (May::Live, 90_000, 1)] {
        for at in 0..3 {
            let mut answers = vec![(May::Live, 7, 1), (May::Live, 8, 1)];
            answers.insert(at, lie);
            let agreed = agree(said(&answers)).unwrap();
            assert_eq!((agreed.may, agreed.next, agreed.site_id, agreed.servers.len()), (May::Live, 8, [1; 16], 2), "{lie:?} at {at}");
            assert_eq!(agreed.odd.iter().map(|(at, no)| (at.address.ip().to_string(), no.code())).collect::<Vec<_>>(), [(format!("203.0.113.{at}"), ODD)]);
        }
    }
    // One of two: nobody can say which one it is, and the job ends with words.
    for (lie, words) in [((May::Live, 7, 9), "which site this is"), ((May::Preview, 7, 1), "what the key may: 203.0.113.0 says live, 203.0.113.1 says preview"), ((May::Live, 90_000, 1), "the number of the next version: 203.0.113.0 says 7, 203.0.113.1 says 90000")] {
        let error = agree(said(&[(May::Live, 7, 1), lie])).unwrap_err();
        assert!(error.contains(words), "{error}");
    }
    let alone = agree(said(&[(May::Ask, 3, 5)])).unwrap();
    assert_eq!((alone.may, alone.next, alone.servers.len(), alone.odd.len()), (May::Ask, 3, 1, 0));
}

#[test]
fn what_became_of_a_version_is_the_word_of_most_servers() {
    assert_eq!(done_by_most(&[Done::Same, Done::Live]), Some(Done::Live), "one had it from the other already");
    assert_eq!(done_by_most(&[Done::Preview, Done::Live, Done::Live]), Some(Done::Live));
    assert_eq!(done_by_most(&[Done::Preview, Done::Live]), None);
}

#[test]
fn a_version_is_live_on_a_server_only_when_its_answer_says_so() {
    let row = |did: Value, answers: Value| row_of(&json!({"v": 1, "did": did, "version": 3, "answers": answers}));
    assert_eq!(row(json!("waits"), json!("now")), outcome::Answer::Done(Done::Waits));
    for (answers, end) in [("now", outcome::End::Done), ("prepares", outcome::End::NotKnown), ("soon", outcome::End::NotKnown), ("no-server", outcome::End::NotDone), ("later", outcome::End::NotKnown)] {
        let row = row(json!("live"), json!(answers));
        assert_eq!((row.end(), did(&row)), (end, Some(Done::Live)), "{answers}");
    }
    // An answer without the word, and a word of another version, were "live" once.
    for did in [Value::Null, json!("gone"), json!("\u{1b}[2J")] {
        assert!(matches!(row(did, json!("now")), outcome::Answer::NotKnown(_)));
    }
}

/// The job is green only when every server of the site has the version.
#[test]
fn a_job_ends_red_when_a_server_refused_or_did_not_answer_and_names_it() {
    let bed = Bed::new();
    let stranger = Bed::new();
    let secret = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = folder(&bed, "<h1>one</h1>");
    let docs = docs.to_str().unwrap();
    served(&[&bed.proxy, &stranger.proxy], &|addresses| {
        let good = format!("http://{}", addresses[0]);
        // One that does not take the key, and one where nobody is.
        for (other, state, status, front) in [(format!("http://{}", addresses[1]), "refused", 1, "<h1>one</h1>"), ("http://127.0.0.1:9".to_string(), "not-reached", 75, "<h1>two</h1>")] {
            folder(&bed, front);
            let line = ["deploy", docs, "--key-env", "KEY", "--at", &good, "--at", &other];
            let (code, out, err) = azproxy(&bed, &line, &[("KEY", &secret)]);
            assert_eq!(code, status, "{out}{err}");
            assert!(out.contains("is live on") && out.contains("NOT on"), "{out}");
            let json: Vec<&str> = line.into_iter().chain(["--json"]).collect();
            let (code, out, err) = azproxy(&bed, &json, &[("KEY", &secret)]);
            let said: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
            assert_eq!((code, said["exit"].as_i64(), said["did"].as_str()), (status, Some(i64::from(status)), Some("live")), "{out}{err}");
            let mut states: Vec<&str> = said["servers"].as_array().unwrap().iter().filter_map(|row| row["state"].as_str()).collect();
            states.sort_unstable();
            let mut want = ["done", state];
            want.sort_unstable();
            assert_eq!(states, want, "{out}");
        }
    });
    assert_eq!(live_on(&stranger.site), 1);
}

#[test]
fn the_number_of_most_servers_counts() {
    let of = |numbers: &[u64]| {
        let all = numbers.iter().enumerate().map(|(at, next)| (At { address: SocketAddr::from(([203, 0, 113, at as u8], 443)), plain: false }, *next)).collect();
        let (near, far) = by_the_middle(all);
        (near.iter().map(|(_, next)| *next).collect::<Vec<_>>(), far.iter().map(|(_, next)| *next).collect::<Vec<_>>())
    };
    assert_eq!(of(&[7]), (vec![7], vec![]));
    assert_eq!(of(&[7, 9, 8]), (vec![7, 9, 8], vec![]));
    // One that is far ahead or far behind is alone, whichever it is.
    assert_eq!(of(&[1_500, 1, 1_501]), (vec![1_500, 1_501], vec![1]));
    assert_eq!(of(&[12, 1 << 52, 13]), (vec![12, 13], vec![1 << 52]));
    // Two that do not agree: no majority, and the job says so.
    let (near, far) = of(&[1_500, 1]);
    assert_eq!((near.len(), far.len()), (1, 1));
    assert_eq!(of(&[1 << 52]).0.len(), 0, "a number that no package carries");
}

/// The ticket and the package of a deploy go over this connection.
#[test]
fn it_follows_what_the_person_has_blocked() {
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = At { address: door.local_addr().unwrap(), plain: false };
        // The handshake comes with the first byte: this is about the client that is made.
        connect("site.example", &at, &Arc::new(crate::certlook::browser_roots())).is_ok()
    });
}

/// A job cannot agree to public code, so the PHP goes back to the server, and the log of the job has to say it.
#[test]
fn a_job_says_that_the_php_of_its_site_runs_on_the_server() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live).to_text().to_string();
    let docs = folder(&bed, "<h1>old</h1>");
    let json = r#"{ "format": 3, "site": { "name": "P", "hosts": ["site.example.org"], "kind": "php", "php": { "runs": "browser" } }, "package": { "root": "app" },
  "run": { "runtime": { "tool": "php", "version": "8.3.38", "sha256": "sha256-SHA" }, "command": ["php", "-S", "127.0.0.1:${PORT}", "-t", "/app"], "workdir": "/app", "mounts": [{ "guest": "/app", "from": "tree" }] } }"#;
    fs::write(docs.join("azproxy.json"), json.replace("SHA", &"ab".repeat(32))).unwrap();
    fs::create_dir_all(docs.join("app")).unwrap();
    fs::write(docs.join("app/index.php"), "<?php echo 1;").unwrap();
    // The proxy takes an app when the socket of a runner is there.
    fs::write(crate::runner_says::socket_for(bed.proxy.base_root()), "").unwrap();
    served(&[&bed.proxy], &|addresses| {
        let at = format!("http://{}", addresses[0]);
        let (code, out, err) = azproxy(&bed, &["deploy", docs.to_str().unwrap(), "--key-env", "AZPAGES_KEY", "--at", &at, "--ask"], &[("AZPAGES_KEY", secret.as_str())]);
        assert!(err.contains("warning: the PHP of this site runs on the server: a deploy key cannot say yes"), "{code} {out}{err}");
    });
}
