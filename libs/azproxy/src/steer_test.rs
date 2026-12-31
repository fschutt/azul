use super::*;
use crate::{args, help, serverlist::Member};

fn parsed(words: &[&str]) -> Parsed {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    args::parse(help::find("install").unwrap(), &words).unwrap()
}

fn two() -> ServerList {
    let member = |name: &str, byte: u8, addresses: &[&str]| Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: addresses.iter().map(|address| address.parse().unwrap()).collect(), place: None, port: None };
    ServerList { network: "main".to_string(), origin: crate::fixtures::ORIGIN, serial: 2, issued: 1_800_000_000, members: vec![member("fra1", 1, &["203.0.113.10", "2001:db8::10"]), member("sfo1", 2, &["198.51.100.7"])] }
}

#[test]
fn the_dns_name_is_a_host_name_with_a_dot() {
    assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h", "--dns", "Main.Pages.Example.org."])).unwrap().name.as_deref(), Some("main.pages.example.org"));
    for bad in ["localhost", "a b.example.org", "-x.example.org"] {
        assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h", "--dns", bad])).unwrap_err().exit, 64, "{bad}");
    }
    assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h"])).unwrap(), DnsAsk::default());
}

#[test]
fn the_records_line_names_each_address_with_its_server_and_says_it_wrote_nothing() {
    assert_eq!(records_line("main.pages.example.org", &wanted(&two())), "DNS: main.pages.example.org wants A 203.0.113.10 (fra1), AAAA 2001:db8::10 (fra1), A 198.51.100.7 (sfo1); not proxied, TTL 300; not written (no --token)\n");
    assert_eq!(records_line("x.example.org", &[]), "DNS: x.example.org wants no address record (the network has no server with an address); not written (no --token)\n");
}

fn seen(name: &str, address: &str, answered: bool) -> Seen {
    Seen { name: name.to_string(), login: format!("root@{address}"), addresses: vec![address.parse().unwrap()], answered }
}

fn addresses(list: &[&str]) -> Vec<IpAddr> {
    list.iter().map(|address| address.parse().unwrap()).collect()
}

#[test]
fn a_name_with_an_address_of_every_server_that_answered_has_no_dns_line() {
    let servers = [seen("fra1", "203.0.113.10", true), seen("sfo1", "198.51.100.7", true)];
    assert_eq!(status_line("main.example.org", "main", &addresses(&["203.0.113.10", "198.51.100.7"]), &servers), None);
}

#[test]
fn a_missing_address_and_a_stranger_are_named_with_the_install_that_writes_the_records() {
    let servers = [seen("fra1", "203.0.113.10", true), seen("sfo1", "198.51.100.7", true)];
    let line = status_line("main.example.org", "main", &addresses(&["203.0.113.10", "192.0.2.99"]), &servers).unwrap();
    assert_eq!(line, "DNS: main.example.org lacks A 198.51.100.7 of sfo1; has 192.0.2.99, which is no server of main. Fix: azproxy install root@203.0.113.10 --network main --token - < TOKEN-FILE\n");
}

#[test]
fn a_dead_address_of_a_server_that_did_not_answer_names_the_remove() {
    let servers = [seen("fra1", "203.0.113.10", true), seen("sfo1", "198.51.100.7", false)];
    let line = status_line("main.example.org", "main", &addresses(&["203.0.113.10", "198.51.100.7"]), &servers).unwrap();
    assert_eq!(line, "DNS: main.example.org has 198.51.100.7 of sfo1, which did not answer. Fix: azproxy remove sfo1 --forget --yes --token - < TOKEN-FILE\n");
}

/// The name that the computer of the owner keeps for a network.
#[cfg(feature = "install")]
mod name_of_a_network {
    use azul_storage::testing::TempDir;

    use super::*;
    use crate::{fixtures::keep_list, home::Home};

    /// The computer of the owner, who signed the list [`two`].
    fn home_with_a_list(dir: &TempDir) -> Home {
        let home = Home::new(dir.path().join("home"));
        keep_list(&home, &two(), &home.control_keys(true).unwrap().keys);
        home
    }

    #[test]
    fn the_name_is_kept_for_the_network_and_printed_after_each_change() {
        let dir = TempDir::new("azproxy-steer");
        let home = home_with_a_list(&dir);
        let mut out = Vec::new();
        after_change(&home, "main", Some(&two()), &DnsAsk::default(), None, &mut out).unwrap();
        assert!(out.is_empty(), "no name, no line");
        after_change(&home, "main", Some(&two()), &DnsAsk { name: Some("main.pages.example.org".to_string()) }, None, &mut out).unwrap();
        assert!(String::from_utf8(out.clone()).unwrap().starts_with("DNS: main.pages.example.org wants A 203.0.113.10"));
        assert_eq!(name_of(&home, "main").unwrap().as_deref(), Some("main.pages.example.org"));
        assert_eq!(name_of(&home, "other").unwrap(), None);
        out.clear();
        after_change(&home, "main", None, &DnsAsk::default(), None, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("wants no address record"));
        std::fs::write(home.notes_of(&two().origin).dns_file(), "azproxy-dns 1\nname a b\n").unwrap();
        assert_eq!(name_of(&home, "main").unwrap_err().exit, 78);
        // The network was deleted and founded again: its name in DNS is given anew.
        keep_list(&home, &ServerList { origin: [9; 16], ..two() }, &home.control_keys(false).unwrap().keys);
        assert_eq!(name_of(&home, "main").unwrap(), None);
        let ask = DnsAsk { name: Some("other.example.org".to_string()) };
        assert_eq!(after_change(&home, "other", Some(&two()), &ask, None, &mut Vec::new()).unwrap_err().code, "no-list");
    }

    #[test]
    fn a_writer_replaces_the_printed_line() {
        let dir = TempDir::new("azproxy-steer");
        let home = home_with_a_list(&dir);
        let mut seen: Vec<(String, usize)> = Vec::new();
        let mut write = |name: &str, wanted: &[(IpAddr, String)]| -> Result<String, Failure> {
            seen.push((name.to_string(), wanted.len()));
            Ok("DNS: written\n".to_string())
        };
        let mut out = Vec::new();
        after_change(&home, "main", Some(&two()), &DnsAsk { name: Some("main.example.org".to_string()) }, Some(&mut write), &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "DNS: written\n");
        assert_eq!(seen, vec![("main.example.org".to_string(), 3)]);
    }
}

/// A Cloudflare in memory: one zone, its records, the batch call. It answers only the token `tok-123`.
#[cfg(feature = "install")]
mod cloudflare {
    use std::sync::Mutex;

    use azul_storage::{HttpCall, HttpReply, Method, Transport};
    use azworkspace_core::{cloudflare::Endpoints, stalwart_plan::Secret};
    use serde_json::{json, Value};

    use super::*;

    const TOKEN: &str = "tok-123";
    const ZONE: &str = "0123456789abcdef0123456789abcdef";

    struct Fake {
        records: Mutex<Vec<Value>>,
        next: Mutex<u32>,
        batches: Mutex<u32>,
    }

    fn record(id: &str, kind: &str, name: &str, content: &str, ours: bool) -> Value {
        json!({ "id": id, "type": kind, "name": name, "content": content, "ttl": 1, "proxied": false, "comment": if ours { Value::from("azlin") } else { Value::Null } })
    }

    fn fake(records: Vec<Value>) -> Fake {
        Fake { records: Mutex::new(records), next: Mutex::new(0), batches: Mutex::new(0) }
    }

    fn ok(result: Value) -> HttpReply {
        HttpReply { status: 200, headers: Vec::new(), body: json!({ "success": true, "errors": [], "result": result, "result_info": { "total_pages": 1 } }).to_string().into_bytes() }
    }

    impl Transport for Fake {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if !call.headers.iter().any(|(name, value)| name == "Authorization" && value == &format!("Bearer {TOKEN}")) {
                return Ok(HttpReply { status: 403, headers: Vec::new(), body: br#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}]}"#.to_vec() });
            }
            let path = call.url.strip_prefix(azworkspace_core::cloudflare::API_BASE).ok_or("not cloudflare")?;
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            match (&call.method, path) {
                (Method::Get, "/zones") => {
                    let wanted = query.split('&').find_map(|pair| pair.strip_prefix("name=")).unwrap_or_default();
                    Ok(ok(if wanted == "example.org" { json!([{ "id": ZONE, "name": "example.org", "status": "active" }]) } else { json!([]) }))
                }
                (Method::Get, path) if path == format!("/zones/{ZONE}/dns_records") => Ok(ok(Value::Array(self.records.lock().unwrap().clone()))),
                (Method::Post, path) if path == format!("/zones/{ZONE}/dns_records/batch") => {
                    *self.batches.lock().unwrap() += 1;
                    let body: Value = serde_json::from_slice(&call.body).unwrap();
                    let mut records = self.records.lock().unwrap();
                    for delete in body["deletes"].as_array().unwrap() {
                        records.retain(|record| record["id"] != delete["id"]);
                    }
                    for post in body["posts"].as_array().unwrap() {
                        let mut next = self.next.lock().unwrap();
                        *next += 1;
                        let mut made = post.clone();
                        made["id"] = json!(format!("new{next}"));
                        records.push(made);
                    }
                    Ok(ok(json!({})))
                }
                _ => Err(format!("no route {path}")),
            }
        }
    }

    fn at(fake: &Fake, name: &str) -> Vec<(String, bool, u64, bool)> {
        let mut out: Vec<_> = fake
            .records
            .lock()
            .unwrap()
            .iter()
            .filter(|record| record["name"] == name)
            .map(|record| (format!("{} {}", record["type"].as_str().unwrap(), record["content"].as_str().unwrap()), record["comment"] == "azlin", record["ttl"].as_u64().unwrap(), record["proxied"].as_bool().unwrap_or(true)))
            .collect();
        out.sort();
        out
    }

    fn write(fake: &Fake, token: &str, wanted: &[(IpAddr, String)]) -> Result<Wrote, Failure> {
        write_records(fake, Endpoints::production(), Secret::new(token), "main.example.org", wanted)
    }

    #[test]
    fn the_records_of_every_address_are_made_and_nothing_else_is_touched() {
        let cf = fake(vec![record("mx1", "MX", "example.org", "mail.example.org", false), record("a1", "A", "www.example.org", "192.0.2.1", false)]);
        let wrote = write(&cf, TOKEN, &wanted(&two())).unwrap();
        assert_eq!(wrote.created, vec!["A 203.0.113.10", "AAAA 2001:db8::10", "A 198.51.100.7"]);
        assert_eq!(wrote.line(), "DNS: main.example.org in the zone example.org at Cloudflare: made A 203.0.113.10, AAAA 2001:db8::10, A 198.51.100.7\n");
        assert_eq!(*cf.batches.lock().unwrap(), 1, "one batch");
        let made = at(&cf, "main.example.org");
        assert_eq!(made.len(), 3);
        assert!(made.iter().all(|(_, ours, ttl, proxied)| *ours && *ttl == 300 && !*proxied), "{made:?}");
        assert_eq!(at(&cf, "www.example.org").len(), 1);
        assert_eq!(at(&cf, "example.org").len(), 1);
        let again = write(&cf, TOKEN, &wanted(&two())).unwrap();
        assert_eq!((again.created.len(), again.kept.len(), again.deleted.len()), (0, 3, 0));
        assert_eq!(*cf.batches.lock().unwrap(), 1, "nothing to write the second time");
    }

    #[test]
    fn a_server_that_left_loses_its_record_and_a_record_of_someone_else_stays() {
        let cf = fake(vec![
            record("a1", "A", "main.example.org", "203.0.113.10", true),
            record("a2", "A", "main.example.org", "198.51.100.7", true),
            record("a3", "A", "main.example.org", "192.0.2.50", false),
            record("t1", "TXT", "main.example.org", "\"hello\"", true),
        ]);
        let one = vec![("203.0.113.10".parse().unwrap(), "fra1".to_string())];
        let wrote = write(&cf, TOKEN, &one).unwrap();
        assert_eq!(wrote.deleted, vec!["A 198.51.100.7"]);
        assert_eq!(wrote.foreign, vec!["A 192.0.2.50"]);
        assert_eq!(wrote.kept, vec!["A 203.0.113.10"]);
        let left: Vec<String> = at(&cf, "main.example.org").into_iter().map(|(record, ..)| record).collect();
        assert_eq!(left, vec!["A 192.0.2.50", "A 203.0.113.10", "TXT \"hello\""]);
        // the last server leaves: only the records of azproxy go
        let none = write(&cf, TOKEN, &[]).unwrap();
        assert_eq!(none.deleted, vec!["A 203.0.113.10"]);
        let left: Vec<String> = at(&cf, "main.example.org").into_iter().map(|(record, ..)| record).collect();
        assert_eq!(left, vec!["A 192.0.2.50", "TXT \"hello\""]);
    }

    #[test]
    fn a_moved_address_replaces_the_old_record_once() {
        let cf = fake(vec![record("a1", "A", "main.example.org", "198.51.100.7", true)]);
        let wrote = write(&cf, TOKEN, &[("203.0.113.10".parse().unwrap(), "fra1".to_string())]).unwrap();
        assert_eq!((wrote.created.clone(), wrote.deleted.clone()), (vec!["A 203.0.113.10".to_string()], vec!["A 198.51.100.7".to_string()]));
        let left: Vec<String> = at(&cf, "main.example.org").into_iter().map(|(record, ..)| record).collect();
        assert_eq!(left, vec!["A 203.0.113.10"]);
    }

    #[test]
    fn a_record_of_someone_else_at_the_name_blocks_a_single_address() {
        let cf = fake(vec![record("a3", "A", "main.example.org", "192.0.2.50", false)]);
        let wrote = write(&cf, TOKEN, &[("203.0.113.10".parse().unwrap(), "fra1".to_string())]).unwrap();
        assert_eq!(wrote.blocked, vec!["A 203.0.113.10"]);
        assert!(wrote.line().contains("not made A 203.0.113.10, because the name holds a record that azproxy did not write"), "{}", wrote.line());
        assert_eq!(at(&cf, "main.example.org").len(), 1);
    }

    #[test]
    fn a_refused_token_and_a_name_of_no_zone_fail_without_the_token_in_the_words() {
        let cf = fake(Vec::new());
        let denied = write(&cf, "tok-wrong-secret", &wanted(&two())).unwrap_err();
        assert_eq!((denied.exit, denied.code.as_str()), (77, "dns-token-denied"));
        assert!(!format!("{denied:?}").contains("tok-wrong-secret"));
        assert!(denied.message.contains("Zone -> DNS -> Edit"), "{}", denied.message);
        assert!(denied.message.contains(CLOUDFLARE_TOKENS_URL), "{}", denied.message);
        let stranger = write_records(&cf, Endpoints::production(), Secret::new(TOKEN), "pages.other.net", &wanted(&two())).unwrap_err();
        assert_eq!((stranger.exit, stranger.code.as_str()), (2, "dns-no-zone"));
    }

    #[test]
    fn the_token_is_one_line_of_the_standard_input() {
        assert_eq!(read_token(b"  tok-123\n".to_vec()).unwrap().expose(), "tok-123");
        assert_eq!(read_token(Vec::new()).unwrap_err().exit, 64);
        assert_eq!(read_token(b"two words\n".to_vec()).unwrap_err().exit, 64);
        assert_eq!(read_token(vec![b'a'; TOKEN_MAX + 1]).unwrap_err().exit, 64);
        assert_eq!(read_token(vec![0xff, 0xfe]).unwrap_err().exit, 64);
        let refused = read_token(b"secret part\n".to_vec()).unwrap_err();
        assert!(!refused.message.contains("secret"), "{}", refused.message);
    }

    #[test]
    fn plan_reports_skip_add_remove_and_foreign_without_writing() {
        let cf = fake(vec![
            record("a1", "A", "main.example.org", "203.0.113.10", true),
            record("a2", "A", "main.example.org", "198.51.100.99", true),
            record("g1", "A", "main.example.org", "185.199.108.153", false),
        ]);
        let wanted_list = vec![
            ("203.0.113.10".parse().unwrap(), "fra1".to_string()),
            ("198.51.100.7".parse().unwrap(), "sfo1".to_string()),
        ];
        let plan = plan_records(&cf, Endpoints::production(), Secret::new(TOKEN), "main.example.org", &wanted_list).unwrap();
        assert_eq!(*cf.batches.lock().unwrap(), 0, "plan must not send any batch");
        assert_eq!(plan.keep, vec!["A 203.0.113.10"]);
        assert_eq!(plan.add, vec!["A 198.51.100.7"]);
        assert_eq!(plan.remove_ours, vec!["A 198.51.100.99"]);
        assert_eq!(plan.foreign, vec!["A 185.199.108.153"]);
        let text = plan.lines();
        assert!(text.contains("skip    A 203.0.113.10"), "{text}");
        assert!(text.contains("add     A 198.51.100.7"), "{text}");
        assert!(text.contains("remove  A 198.51.100.99"), "{text}");
        assert!(text.contains("warning existing non-azproxy record A 185.199.108.153"), "{text}");
        let json = plan.to_json();
        assert_eq!(json["ttl"], 300);
        assert_eq!(json["proxied"], false);
    }

    #[test]
    fn sync_refuses_foreign_without_replace_and_replaces_with_rollback_output() {
        let cf = fake(vec![
            record("g1", "A", "main.example.org", "185.199.108.153", false),
            record("g2", "A", "main.example.org", "185.199.109.153", false),
        ]);
        let wanted_list = vec![("203.0.113.10".parse().unwrap(), "fra1".to_string())];
        let refused = write_records_with(&cf, Endpoints::production(), Secret::new(TOKEN), "main.example.org", &wanted_list, false).unwrap();
        assert_eq!(refused.blocked, vec!["A 203.0.113.10"]);
        assert!(refused.replaced_old.is_empty());
        assert!(refused.line().contains("--replace"), "{}", refused.line());
        assert_eq!(at(&cf, "main.example.org").len(), 2, "foreign records stay without --replace");

        let replaced = write_records_with(&cf, Endpoints::production(), Secret::new(TOKEN), "main.example.org", &wanted_list, true).unwrap();
        assert!(replaced.blocked.is_empty());
        assert!(replaced.foreign.is_empty());
        assert_eq!(replaced.created, vec!["A 203.0.113.10"]);
        assert!(replaced.replaced_old.contains(&"A 185.199.108.153".to_string()), "{:?}", replaced.replaced_old);
        assert!(replaced.replaced_old.contains(&"A 185.199.109.153".to_string()), "{:?}", replaced.replaced_old);
        assert!(replaced.line().contains("replaced old"), "{}", replaced.line());
        assert!(replaced.line().contains("185.199.108.153"), "{}", replaced.line());
        let left: Vec<String> = at(&cf, "main.example.org").into_iter().map(|(record, ..)| record).collect();
        assert_eq!(left, vec!["A 203.0.113.10"]);
    }
}

#[test]
fn a_name_with_no_address_says_so() {
    let servers = [seen("fra1", "203.0.113.10", true)];
    let line = status_line("main.example.org", "main", &[], &servers).unwrap();
    assert!(line.starts_with("DNS: main.example.org has no address; lacks A 203.0.113.10 of fra1. Fix: azproxy install root@203.0.113.10"), "{line}");
}

#[test]
fn detect_dns_provider_recognizes_cloudflare_ns_hosts() {
    let cf = vec!["ADA.NS.CLOUDFLARE.COM.".to_string(), "matteo.ns.cloudflare.com".to_string()];
    assert_eq!(detect_dns_provider(&cf), DnsProvider::Cloudflare);
    let mixed = vec!["ns1.example.net".to_string(), "bob.ns.cloudflare.com".to_string()];
    assert_eq!(detect_dns_provider(&mixed), DnsProvider::Cloudflare);
    let other = vec!["ns1.digitalocean.com".to_string(), "ns2.digitalocean.com".to_string()];
    assert_eq!(detect_dns_provider(&other), DnsProvider::Other);
    assert_eq!(detect_dns_provider(&[]), DnsProvider::Other);
}

#[test]
fn dns_matches_compares_deduplicated_sets() {
    let wanted = wanted(&two());
    let exact = addresses(&["198.51.100.7", "203.0.113.10", "2001:db8::10", "203.0.113.10"]);
    assert!(dns_matches(&exact, &wanted));
    let missing = addresses(&["203.0.113.10"]);
    assert!(!dns_matches(&missing, &wanted));
    let extra = addresses(&["198.51.100.7", "203.0.113.10", "2001:db8::10", "192.0.2.9"]);
    assert!(!dns_matches(&extra, &wanted));
    assert!(dns_matches(&[], &[]));
}

#[test]
fn dns_token_guidance_includes_provider_permissions_url_and_command() {
    let ips = vec!["203.0.113.10".to_string(), "2001:db8::10".to_string()];
    let cf = dns_token_guidance(DnsProvider::Cloudflare, "main.pages.example.org", &ips, "currently has no address");
    assert!(cf.contains("Cloudflare"), "{cf}");
    assert!(cf.contains("A 203.0.113.10"), "{cf}");
    assert!(cf.contains("AAAA 2001:db8::10"), "{cf}");
    assert!(cf.contains("TTL 300"), "{cf}");
    assert!(cf.contains("proxied: false"), "{cf}");
    assert!(cf.contains("Zone -> DNS -> Edit"), "{cf}");
    assert!(cf.contains("example.org"), "{cf}");
    assert!(cf.contains("no Global API Key"), "{cf}");
    assert!(cf.contains(CLOUDFLARE_TOKENS_URL), "{cf}");
    assert!(cf.contains("--token - < cf.token"), "{cf}");
    assert!(cf.contains("--replace"), "{cf}");

    let other = dns_token_guidance(DnsProvider::Other, "main.example.org", &ips, "currently points to 192.0.2.1");
    assert!(other.contains("Other / unknown"), "{other}");
    assert!(other.contains("manually at your DNS provider"), "{other}");
    assert!(other.contains("A 203.0.113.10"), "{other}");
    assert!(other.contains(CLOUDFLARE_TOKENS_URL), "{other}");
    assert!(other.contains("--token - < cf.token"), "{other}");
}
