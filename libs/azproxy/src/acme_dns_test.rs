use std::sync::Mutex;

use azul_storage::{testing::TempDir, HttpReply};

use super::*;

const TOKEN: &str = "tok-secret-7";
const HOST: &str = "wp.example.org";
const NOW: u64 = 1_800_000_000;

/// The records of the zone `example.org` at Cloudflare, as its API lists, makes and deletes them for the token [`TOKEN`]. Known
/// deviations: one zone, no paging, no check of a record's type or text (an identical one is refused, as the real API does), a list is filtered by the name in the address only.
struct Fake {
    records: Mutex<Vec<Value>>,
    calls: Mutex<Vec<String>>,
    /// The answer to a new record does not say its identifier.
    silent: bool,
}

impl Fake {
    fn new(records: Vec<Value>) -> Fake {
        Fake { records: Mutex::new(records), calls: Mutex::new(Vec::new()), silent: false }
    }

    fn contents(&self) -> Vec<String> {
        self.records.lock().unwrap().iter().map(|record| record["content"].as_str().unwrap().to_string()).collect()
    }
}

fn record(id: &str, content: &str, comment: Option<&str>) -> Value {
    json!({ "id": id, "type": "TXT", "name": "_acme-challenge.wp.example.org", "content": content, "comment": comment })
}

impl Transport for Fake {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let path = call.url.strip_prefix(CLOUDFLARE_API).ok_or("another address than the API")?;
        self.calls.lock().unwrap().push(format!("{} {path}", call.method.as_str()));
        let reply = |status: u16, body: Value| Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() });
        if !call.headers.contains(&("Authorization".to_string(), format!("Bearer {TOKEN}"))) {
            return reply(403, json!({ "success": false, "errors": [{ "code": 9109, "message": "Invalid access token" }] }));
        }
        let mut records = self.records.lock().unwrap();
        if let Some(name) = path.strip_prefix("/zones?name=") {
            // More than what was asked for comes with it, first: a client takes the zone of the very name.
            let zones = match name {
                "example.org" => json!([{ "id": "z9", "name": "example.org.evil.net" }, { "id": "z1", "name": "example.org" }]),
                "odd.net" => json!([{ "id": "z1/../z9", "name": "odd.net" }]),
                _ => json!([]),
            };
            return reply(200, json!({ "success": true, "result": zones }));
        }
        match (call.method, path) {
            (Method::Post, "/zones/z1/dns_records") => {
                let mut made: Value = serde_json::from_slice(&call.body).unwrap();
                if records.iter().any(|record| record["name"] == made["name"] && record["content"] == made["content"]) {
                    return reply(400, json!({ "success": false, "errors": [{ "code": 81058, "message": "An identical record already exists." }] }));
                }
                let id = format!("n{}", records.len());
                made["id"] = json!(id);
                records.push(made);
                reply(200, if self.silent { json!({ "success": true, "result": {} }) } else { json!({ "success": true, "result": { "id": id } }) })
            }
            (Method::Get, "/zones/z1/dns_records?type=TXT&name=_acme-challenge.wp.example.org&per_page=100") => reply(200, json!({ "success": true, "result": *records })),
            (Method::Delete, path) if path.starts_with("/zones/z1/dns_records/") => {
                let id = path.rsplit('/').next().unwrap().to_string();
                records.retain(|record| record["id"] != id.as_str());
                reply(200, json!({ "success": true, "result": { "id": id } }))
            }
            _ => reply(404, json!({ "success": false, "errors": [{ "code": 7003, "message": format!("no route for {TOKEN}\nsecond line") }] })),
        }
    }
}

fn cloudflare(token: &str) -> Config {
    Config::cloudflare(token.as_bytes().to_vec(), 30).unwrap()
}

#[test]
fn the_proof_adds_one_text_record_beside_the_others_and_takes_only_that_one_away() {
    let fake = Fake::new(vec![record("a", "\"someone-else\"", None), record("b", "\"an-older-proof\"", Some(COMMENT)), record("c", "\"abc_DEF-2\"", Some("mine"))]);
    let config = cloudflare(TOKEN);
    let mut hook = config.hook_over(Some(&fake), NOW).unwrap();
    hook.present(HOST, "abc_DEF-1").unwrap();
    let made = fake.records.lock().unwrap().last().unwrap().clone();
    assert_eq!((made["type"].as_str(), made["name"].as_str(), made["content"].as_str()), (Some("TXT"), Some("_acme-challenge.wp.example.org"), Some("\"abc_DEF-1\"")));
    assert_eq!((made["ttl"].as_u64(), made["comment"].as_str()), (Some(60), Some("azlin")));
    hook.cleanup(HOST, "abc_DEF-1").unwrap();
    assert_eq!(fake.contents(), ["\"someone-else\"", "\"an-older-proof\"", "\"abc_DEF-2\""]);
    fake.calls.lock().unwrap().clear();
    hook.cleanup(HOST, "abc_DEF-1").unwrap();
    assert!(!fake.calls.lock().unwrap().iter().any(|call| call.starts_with("DELETE")), "nothing left to delete");
}

#[test]
fn a_record_that_was_made_without_an_identifier_is_known_by_its_text_and_no_other_proof_goes() {
    let fake = Fake { silent: true, ..Fake::new(vec![record("b", "\"the-proof-of-another-server\"", Some(COMMENT))]) };
    let config = cloudflare(TOKEN);
    let mut hook = config.hook_over(Some(&fake), NOW).unwrap();
    hook.present(HOST, "abc_DEF-1").unwrap();
    assert_eq!(fake.contents(), ["\"the-proof-of-another-server\"", "\"abc_DEF-1\""]);
    hook.cleanup(HOST, "abc_DEF-1").unwrap();
    assert_eq!(fake.contents(), ["\"the-proof-of-another-server\""]);
}

#[test]
fn a_proof_that_another_server_put_there_is_taken_and_left_to_that_server() {
    let fake = Fake::new(Vec::new());
    let (one, two) = (cloudflare(TOKEN), cloudflare(TOKEN));
    let mut first = one.hook_over(Some(&fake), NOW).unwrap();
    let mut second = two.hook_over(Some(&fake), NOW).unwrap();
    first.present(HOST, "the-same-proof").unwrap();
    second.present(HOST, "the-same-proof").unwrap();
    second.cleanup(HOST, "the-same-proof").unwrap();
    assert_eq!(fake.contents(), ["\"the-same-proof\""], "the authority has perhaps not looked for the first server yet");
    first.cleanup(HOST, "the-same-proof").unwrap();
    assert!(fake.contents().is_empty());
}

#[test]
fn a_proof_that_a_stopped_proxy_left_there_is_deleted_a_day_later_and_nothing_else_is() {
    let proof = "a".repeat(PROOF_LEN);
    let of = |id: &str, content: &str, comment: Option<&str>, created: Option<&str>| {
        let mut one = record(id, content, comment);
        one["created_on"] = json!(created);
        one
    };
    // NOW is 2027-01-15 08:00 UTC.
    let (old, young) = (Some("2027-01-14T07:59:00.123456Z"), Some("2027-01-14T08:01:00Z"));
    let kept = vec![of("b", &proof, Some(COMMENT), young), of("c", &proof, None, old), of("d", &proof, Some("azlin mail"), old), of("e", "a text of a person", Some(COMMENT), old), of("f", &proof, Some(COMMENT), None), {
        // A list of Cloudflare that has more than the name that was asked for.
        let mut other = of("g", &proof, Some(COMMENT), old);
        other["name"] = json!("_acme-challenge.other.example.org");
        other
    }];
    let fake = Fake::new([vec![of("a", &format!("\"{proof}\""), Some(COMMENT), old)], kept.clone()].concat());
    let config = cloudflare(TOKEN);
    let mut hook = config.hook_over(Some(&fake), NOW).unwrap();
    hook.present(HOST, "new").unwrap();
    hook.cleanup(HOST, "new").unwrap();
    assert_eq!(*fake.records.lock().unwrap(), kept);
}

#[test]
fn a_refused_token_a_name_of_no_zone_and_no_answer_fail_without_the_token_in_the_words() {
    struct Down;
    impl Transport for Down {
        fn send(&self, _: &HttpCall) -> Result<HttpReply, String> {
            Err(format!("connection refused, {TOKEN}"))
        }
    }
    let fake = Fake::new(Vec::new());
    let wrong = cloudflare("tok-wrong-secret");
    let denied = wrong.hook_over(Some(&fake), NOW).unwrap().present(HOST, "v").unwrap_err();
    assert_eq!((denied.exit, denied.code.as_str()), (77, "dns-token-denied"));
    let config = cloudflare(TOKEN);
    let stranger = config.hook_over(Some(&fake), NOW).unwrap().present("wp.other.net", "v").unwrap_err();
    assert_eq!((stranger.exit, stranger.code.as_str()), (2, "dns-no-zone"));
    let odd_id = config.hook_over(Some(&fake), NOW).unwrap().present("odd.net", "v").unwrap_err();
    assert_eq!(odd_id.code, "dns-no-zone", "an identifier that would lead to another address is none");
    let down = config.hook_over(Some(&Down), NOW).unwrap().present(HOST, "v").unwrap_err();
    assert_eq!((down.exit, down.code.as_str()), (75, "dns-unreachable"));
    let hook = Cloudflare { transport: &fake, token: TOKEN, now: NOW, made: Vec::new() };
    let odd = hook.call(Method::Get, "/nowhere", None, HOST).unwrap_err();
    assert_eq!(odd.message, "Cloudflare answered 404: no route for ... second line");
    for failure in [denied, stranger, down, odd] {
        assert!(!format!("{failure:?}").contains("secret"), "{failure:?}");
    }
    assert!(config.hook_over(None, NOW).err().is_some_and(|failure| failure.code == "dns-unreachable"));
    assert_eq!(format!("{config:?}"), "Config { wait: 30, provider: \"cloudflare\" }", "a printout holds no token");
}

#[test]
fn the_token_is_one_line_of_the_standard_input() {
    for bad in [Vec::new(), b"two words\n".to_vec(), vec![b'a'; TOKEN_MAX + 1], vec![0xff, 0xfe], b"secret\ntwo".to_vec()] {
        let refused = Config::cloudflare(bad, 0).unwrap_err();
        assert!(refused.exit == 64 && !refused.message.contains("secret"), "{}", refused.message);
    }
    let Provider::Cloudflare { token } = cloudflare("  tok-1\n").provider else { panic!("another provider") };
    assert_eq!(token.as_str(), "tok-1");
}

#[test]
fn the_file_of_a_site_is_written_and_read_again_and_other_text_is_refused_without_its_words() {
    let hook = CommandHook { program: "/opt/my hook".into(), timeout: Duration::from_secs(1), vars: vec![("API_KEY".to_string(), "a b=c".to_string()), ("ZONE".to_string(), "z".to_string())] };
    for config in [cloudflare(TOKEN), Config::hook(&hook, 0).unwrap()] {
        let again = Config::parse(&config.to_text()).unwrap();
        assert_eq!((again.to_text().as_str(), again.wait), (config.to_text().as_str(), config.wait));
    }
    let good = cloudflare(TOKEN).to_text().to_string();
    for (from, to) in [("wait 30", "wait 901"), ("wait 30", "wait x"), ("provider cloudflare", "provider route53"), ("token tok", "token tok with"), ("azproxy-acme-dns 1", "azproxy-acme-dns 2"), ("provider cloudflare", "provider hook")] {
        let failure = Config::parse(&good.replace(from, to)).unwrap_err();
        assert!(failure.exit == 78 && !failure.message.contains("secret"), "{to}: {}", failure.message);
    }
    assert!(Config::parse(&format!("{good}more 1\n")).is_err());
    assert!(Config::parse(&format!("{HEADER}\nwait 0\nprovider hook\nprogram hook.sh\n")).is_err(), "a program without a folder would be looked up");
    for value in ["", "two\nlines"] {
        let odd = CommandHook { vars: vec![("X".to_string(), value.to_string())], ..hook.clone() };
        assert_eq!(Config::hook(&odd, 0).unwrap_err().exit, 64, "{value:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_that_others_can_read_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-acme-dns");
    let site = Store::new(dir.path().join("state")).ensure_site(HOST).unwrap();
    assert!(Config::load(&site).is_err(), "no file");
    cloudflare(TOKEN).save(&site).unwrap();
    assert_eq!(std::fs::metadata(file(&site)).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(Config::load(&site).unwrap().api(), Some(CLOUDFLARE_API));
    std::fs::set_permissions(file(&site), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(Config::load(&site).is_err());
}

#[cfg(unix)]
#[test]
fn the_command_of_the_person_gets_its_words_and_its_variables() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-acme-dns");
    let program = dir.path().join("hook.sh");
    let said = dir.path().join("said");
    std::fs::write(&program, format!("#!/bin/sh\necho \"$1 $2 $3 $API_KEY\" >> '{}'\n", said.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config::hook(&CommandHook { program, timeout: Duration::from_secs(10), vars: vec![("API_KEY".to_string(), "k 1".to_string())] }, 0).unwrap();
    assert_eq!(config.api(), None);
    let mut hook = config.hook_over(None, NOW).unwrap();
    hook.present(HOST, "v1").unwrap();
    hook.cleanup(HOST, "v1").unwrap();
    assert_eq!(std::fs::read_to_string(said).unwrap(), "present wp.example.org v1 k 1\ncleanup wp.example.org v1 k 1\n");
}

#[test]
fn the_token_of_a_removed_site_is_deleted_and_nothing_else_of_it() {
    let dir = TempDir::new("azproxy-acme-dns");
    let proxy = Store::new(dir.path().join("state"));
    let live = proxy.ensure_site(HOST).unwrap();
    cloudflare(TOKEN).save(&live).unwrap();
    assert!(forget_removed(&proxy, true).is_empty(), "no site was removed");
    let graveyard = proxy.sites_dir().join(".removed");
    for name in ["a.test-1", "a.test-2", "b.test-3"] {
        std::fs::create_dir_all(graveyard.join(name)).unwrap();
        std::fs::write(graveyard.join(name).join("acme.txt"), "x").unwrap();
    }
    for name in ["a.test-1", "b.test-3"] {
        std::fs::write(graveyard.join(name).join("acme-dns.txt"), "x").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(live.root(), graveyard.join("link-4")).unwrap();
    assert_eq!(forget_removed(&proxy, false).len(), 2);
    assert!(!graveyard.join("a.test-1/acme-dns.txt").exists() && !graveyard.join("b.test-3/acme-dns.txt").exists());
    assert!(["a.test-1", "a.test-2", "b.test-3"].iter().all(|name| graveyard.join(name).join("acme.txt").exists()));
    assert!(file(&live).exists(), "a site that is served keeps its token, also when a link in the folder leads to it");
    // One that cannot be deleted (a folder of that name) is said at the start and not at every pass.
    std::fs::create_dir(graveyard.join("a.test-2/acme-dns.txt")).unwrap();
    assert!(forget_removed(&proxy, false).is_empty());
    assert!(forget_removed(&proxy, true)[0].contains("cannot be deleted"));
}
