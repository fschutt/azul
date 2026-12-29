//! The Cloudflare client against a stand-in transport that records every call and answers what the
//! test says: the shape of the calls (address, header, body), what an answer is turned into, and
//! the plan of what is written. The simulator with a zone that changes is in
//! `azlin-workspace-testbeds`.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use serde_json::{json, Value};

use crate::{
    cloudflare::{txt_text, CfRecord, Change, Cloudflare, Endpoints, InTheWay, COMMENT},
    dns::Kind,
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailSpec, Role},
    dns_writer::{CloudflareWriter, DnsWriter, Handoff, RowsWriter, Wanted, WriterKind},
    limits::Limits,
    stalwart_plan::Secret,
};

const TOKEN: &str = "cf-token-that-must-never-be-shown-0123456789";

type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Stub {
        Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn ok(result: &Value) -> Result<HttpReply, String> {
    reply(200, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

fn client(stub: &Stub) -> Cloudflare<'_> {
    Cloudflare::new(stub, Secret::new(TOKEN), Endpoints::production(), Limits::default())
}

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn record(id: &str, kind: &str, name: &str, content: &str, comment: Option<&str>) -> CfRecord {
    CfRecord { id: id.to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 3600, priority: None, proxied: false, comment: comment.map(str::to_string) }
}

fn wanted_of_name(name: &str) -> Expected {
    mail_records(&spec()).into_iter().find(|r| r.name == name).unwrap()
}

fn wanted_of(role: Role) -> Expected {
    mail_records(&spec()).into_iter().find(|r| r.role == role).unwrap()
}

#[test]
fn production_calls_https_only_and_a_local_stack_may_call_the_loopback_in_plain_http() {
    let production = Endpoints::production();
    assert!(production.allows("https://api.cloudflare.com/client/v4/zones"));
    assert!(!production.allows("http://api.cloudflare.com/client/v4/zones"));
    assert!(!production.allows("http://127.0.0.1:8080/client/v4"), "production never speaks plain http, not even to the loopback");
    let local = Endpoints::local("http://127.0.0.1:8080/client/v4/");
    assert_eq!(local.cloudflare_api, "http://127.0.0.1:8080/client/v4");
    assert!(local.allows("http://127.0.0.1:8080/client/v4/zones") && local.allows("http://localhost:9/x") && local.allows("https://anything.example/x"));
    assert!(!local.allows("http://example.org/x"), "a local stack may not call another host in plain http");
    assert!(!local.allows("http://127.0.0.1.evil.example/x"));
    // a production client with a plain base refuses before any call
    let stub = Stub::new(|_| ok(&json!([])));
    let mut plain = Endpoints::production();
    plain.cloudflare_api = "http://api.cloudflare.com".to_string();
    let bad = Cloudflare::new(&stub, Secret::new(TOKEN), plain, Limits::default());
    assert_eq!(bad.zones(None).unwrap_err().key, "azworkspace-cf-url-refused");
    assert!(stub.calls().is_empty());
}

#[test]
fn a_txt_value_is_the_same_with_quotes_or_without_and_cut_or_whole() {
    assert_eq!(txt_text("v=spf1 mx ~all"), "v=spf1 mx ~all");
    assert_eq!(txt_text("\"v=spf1 mx ~all\""), "v=spf1 mx ~all");
    assert_eq!(txt_text("\"p=AAAA\" \"BBBB\""), "p=AAAABBBB");
    assert_eq!(txt_text("\"say \\\"hi\\\"\""), "say \"hi\"");
    assert_eq!(txt_text("  \"x\"  "), "x");
    assert_eq!(txt_text("\"x\" y"), "\"x\" y", "quotes around a part are the text's own");
    assert_eq!(txt_text("\"M\\195\\188ller \\\\ \\\"\u{e4}\\\"\""), "M\u{fc}ller \\ \"\u{e4}\"", "bytes by their number, and characters after a backslash");
    assert_eq!(txt_text("\"\\999\""), "\"\\999\"", "no byte has this number: the text stays as it stands");
    assert_eq!(txt_text(""), "");
}

#[test]
fn the_token_is_in_the_header_and_nowhere_else() {
    let stub = Stub::new(|_| ok(&json!({ "id": "tok1", "status": "active" })));
    let info = client(&stub).verify_token().unwrap();
    assert_eq!((info.id.as_str(), info.status.as_str()), ("tok1", "active"));
    let calls = stub.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, Method::Get);
    assert_eq!(calls[0].url, "https://api.cloudflare.com/client/v4/user/tokens/verify");
    assert!(calls[0].headers.contains(&("Authorization".to_string(), format!("Bearer {TOKEN}"))));
    assert!(!calls[0].url.contains(TOKEN) && calls[0].body.is_empty());
    assert!(!format!("{calls:?}").contains(TOKEN), "the Debug text of a call hides the header");
}

#[test]
fn a_token_that_is_not_active_or_not_accepted_says_so_and_never_shows_itself() {
    let stub = Stub::new(|_| ok(&json!({ "id": "tok1", "status": "expired" })));
    let error = client(&stub).verify_token().unwrap_err();
    assert_eq!(error.key, "azworkspace-cf-token-inactive");
    assert_eq!(error.get("status"), Some("expired"));
    let stub = Stub::new(|_| reply(403, &json!({ "success": false, "errors": [{ "code": 9109, "message": "Invalid access token" }], "result": null })));
    assert_eq!(client(&stub).verify_token().unwrap_err().key, "azworkspace-cf-token-denied");
    let stub = Stub::new(|_| reply(400, &json!({ "success": false, "errors": [{ "code": 1004, "message": format!("bad thing with {TOKEN} in it") }], "result": null })));
    let error = client(&stub).zones(None).unwrap_err();
    assert_eq!(error.key, "azworkspace-cf-error");
    assert_eq!(error.get("code"), Some("1004"));
    assert!(!error.to_string().contains(TOKEN), "{error}");
}

#[test]
fn a_rate_limit_says_how_long_to_wait_and_an_unreadable_answer_is_an_error_not_a_panic() {
    let stub = Stub::new(|_| Ok(HttpReply { status: 429, headers: vec![("Retry-After".to_string(), "7".to_string())], body: Vec::new() }));
    let error = client(&stub).zones(None).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("seconds")), ("azworkspace-cf-rate-limited", Some("7")));
    let stub = Stub::new(|_| Ok(HttpReply { status: 200, headers: Vec::new(), body: b"<html>not json</html>".to_vec() }));
    assert_eq!(client(&stub).zones(None).unwrap_err().key, "azworkspace-cf-answer-unreadable");
    let stub = Stub::new(|_| Err("dns failed: api.cloudflare.com".to_string()));
    assert_eq!(client(&stub).zones(None).unwrap_err().key, "azworkspace-cf-unreachable");
    // a success flag that is false in a 200 is an error too
    let stub = Stub::new(|_| reply(200, &json!({ "success": false, "errors": [], "result": [] })));
    assert_eq!(client(&stub).zones(None).unwrap_err().key, "azworkspace-cf-error");
}

#[test]
fn the_zone_of_a_domain_is_the_domain_or_its_nearest_parent_and_never_a_top_level_name() {
    let stub = Stub::new(|call| {
        let wanted = call.url.split("name=").nth(1).unwrap_or_default().split('&').next().unwrap_or_default().to_string();
        if wanted == "example.org" {
            ok(&json!([{ "id": "z1", "name": "example.org", "status": "active", "name_servers": ["ann.ns.cloudflare.com", "bob.ns.cloudflare.com"], "account": { "id": "a1", "name": "Acme" } }]))
        } else {
            ok(&json!([]))
        }
    });
    let zone = client(&stub).find_zone("Docs.Example.ORG.").unwrap().unwrap();
    assert_eq!((zone.id.as_str(), zone.name.as_str(), zone.account_name.as_str()), ("z1", "example.org", "Acme"));
    assert_eq!(zone.name_servers, vec!["ann.ns.cloudflare.com", "bob.ns.cloudflare.com"]);
    let asked: Vec<String> = stub.calls().iter().map(|c| c.url.split("name=").nth(1).unwrap().split('&').next().unwrap().to_string()).collect();
    assert_eq!(asked, vec!["docs.example.org", "example.org"], "the name itself first, then its parent, and never `org`");
    let none = Stub::new(|_| ok(&json!([])));
    assert!(client(&none).find_zone("example.org").unwrap().is_none());
    assert_eq!(none.calls().len(), 1, "a name with two labels is asked once");
}

#[test]
fn records_are_read_page_by_page_and_a_zone_that_is_too_big_is_refused() {
    let stub = Stub::new(|call| {
        let page = call.url.rsplit("page=").next().unwrap_or("1").parse::<u32>().unwrap_or(1);
        let item = json!({ "id": format!("r{page}"), "type": "TXT", "name": "x.example.org", "content": "\"hello\"", "ttl": 1, "comment": "azlin" });
        reply(200, &json!({ "success": true, "result": [item], "result_info": { "page": page, "per_page": 100, "total_pages": 2 } }))
    });
    let records = client(&stub).records("z1").unwrap();
    assert_eq!(records.len(), 2);
    assert!(records[0].is_ours() && records[0].ttl == 1);
    assert_eq!(stub.calls().len(), 2);
    let endless = Stub::new(|_| reply(200, &json!({ "success": true, "result": [], "result_info": { "total_pages": 99999 } })));
    assert_eq!(client(&endless).records("z1").unwrap_err().key, "azworkspace-cf-too-many");
    assert_eq!(endless.calls().len(), 20, "it stops reading at the cap");
    // an id that Cloudflare did not make never goes into a path
    assert!(client(&endless).records("../zones").is_err());
}

#[test]
fn what_is_there_is_kept_what_is_ours_is_replaced_and_what_is_not_ours_is_a_conflict() {
    let stub = Stub::new(|_| ok(&json!([])));
    let cf = client(&stub);
    let mx = wanted_of(Role::MailExchanger);
    let spf = wanted_of(Role::Spf);
    let dmarc = wanted_of(Role::Dmarc);
    let address = wanted_of(Role::Address);
    // nothing is there: everything is new
    let plan = cf.plan(&[mx.clone(), spf.clone()], &[]);
    assert!(matches!(plan.as_slice(), [Change::Create(_), Change::Create(_)]));
    // the right MX is there (the priority is its own field)
    let mut right_mx = record("m1", "MX", "example.org", "mail.example.org.", None);
    right_mx.priority = Some(10);
    assert!(matches!(cf.plan(std::slice::from_ref(&mx), &[right_mx])[0], Change::Keep(_)));
    // another MX of the user is in the way: it is a conflict and nothing is deleted
    let mut theirs = record("m2", "MX", "example.org", "aspmx.l.google.com", None);
    theirs.priority = Some(1);
    assert!(matches!(&cf.plan(std::slice::from_ref(&mx), &[theirs.clone()])[0], Change::Conflict(_, ids) if ids == &["m2"]));
    // the same, but ours: replaced
    theirs.comment = Some(COMMENT.to_string());
    assert!(matches!(&cf.plan(&[mx], &[theirs])[0], Change::Replace(_, ids) if ids == &["m2"]));
    // an SPF record of the user is in the way; another TXT record at the apex is not
    let other_txt = record("t1", "TXT", "example.org", "\"google-site-verification=abc\"", None);
    assert!(matches!(cf.plan(std::slice::from_ref(&spf), &[other_txt])[0], Change::Create(_)));
    let their_spf = record("t2", "TXT", "example.org", "\"v=spf1 include:_spf.google.com ~all\"", None);
    assert!(matches!(cf.plan(std::slice::from_ref(&spf), &[their_spf])[0], Change::Conflict(..)));
    // the same SPF text, quoted and cut, is kept
    let ours = record("t3", "TXT", "example.org", "\"v=spf1 mx\" \" ~all\"", None);
    assert!(matches!(cf.plan(&[spf], &[ours])[0], Change::Keep(_)));
    // a DMARC policy of the user is in the way: two DMARC records are not valid
    let their_dmarc = record("d1", "TXT", "_dmarc.example.org", "\"v=DMARC1; p=reject\"", None);
    assert!(matches!(cf.plan(&[dmarc], &[their_dmarc])[0], Change::Conflict(..)));
    // an old address of the mail host is in the way
    let old = record("a1", "A", "mail.example.org", "198.51.100.9", None);
    assert!(matches!(cf.plan(&[address], &[old])[0], Change::Conflict(..)));
}

#[test]
fn the_addresses_of_a_page_on_two_servers_are_a_set_and_each_is_added_next_to_the_other() {
    let stub = Stub::new(|_| ok(&json!([])));
    let cf = client(&stub);
    let wanted = Wanted::page("example.org", "docs.example.org", &["203.0.113.1".to_string(), "203.0.113.2".to_string()]);
    assert_eq!(wanted.records.len(), 2);
    let one_there = record("a1", "A", "docs.example.org", "203.0.113.1", None);
    let plan = cf.plan(&wanted.records, &[one_there]);
    assert!(matches!(&plan[0], Change::Keep(_)));
    assert!(matches!(&plan[1], Change::Create(_)), "{plan:?}");
}

#[test]
fn everything_new_goes_in_one_batch_with_the_shapes_cloudflare_documents() {
    let existing = json!([]);
    let stub = Stub::new(move |call| if call.method == Method::Get { ok(&existing) } else { ok(&json!({ "posts": [] })) });
    let wanted = Wanted::mail(&spec());
    let written = client(&stub).apply("z1", &wanted.records, InTheWay::Leave).unwrap();
    assert_eq!(written.created.len(), wanted.records.len());
    let calls = stub.calls();
    let posts: Vec<&HttpCall> = calls.iter().filter(|c| c.method == Method::Post).collect();
    assert_eq!(posts.len(), 1, "one batch, not one call per record");
    assert_eq!(posts[0].url, "https://api.cloudflare.com/client/v4/zones/z1/dns_records/batch");
    assert_eq!(posts[0].content_type, "application/json");
    let body: Value = serde_json::from_slice(&posts[0].body).unwrap();
    assert!(body["deletes"].as_array().unwrap().is_empty());
    let created = body["posts"].as_array().unwrap();
    assert_eq!(created.len(), wanted.records.len());
    let find = |kind: &str, name: &str| created.iter().find(|r| r["type"] == kind && r["name"] == name).unwrap().clone();
    let mx = find("MX", "example.org");
    assert_eq!((mx["content"].as_str(), mx["priority"].as_u64()), (Some("mail.example.org"), Some(10)), "the host and the priority are two fields");
    let a = find("A", "mail.example.org");
    assert_eq!((a["content"].as_str(), a["proxied"].as_bool()), (Some("203.0.113.7"), Some(false)), "the mail host is never behind the proxy");
    let dkim = find("TXT", "v1-rsa._domainkey.example.org");
    assert_eq!(dkim["content"], "v=DKIM1; k=rsa; h=sha256; p=MIIBIjANBgkq");
    assert!(created.iter().all(|r| r["comment"] == COMMENT && r["ttl"].as_u64().is_some()), "every record of ours carries the comment");
    assert!(!String::from_utf8_lossy(&posts[0].body).contains(TOKEN));
    // the names for mail programs: an alias with its target, a service record with its fields in `data`
    let alias = find("CNAME", "autoconfig.example.org");
    assert_eq!(alias["content"], "mail.example.org");
    let imaps = find("SRV", "_imaps._tcp.example.org");
    assert_eq!(imaps["data"], json!({ "priority": 0, "weight": 1, "port": 993, "target": "mail.example.org" }));
    assert!(imaps.get("content").is_none(), "{imaps}");
}

#[test]
fn a_service_record_is_kept_when_its_fields_match_in_either_shape_cloudflare_may_answer_with() {
    let stub = Stub::new(|_| ok(&json!([])));
    let cf = client(&stub);
    let imaps = wanted_of_name("_imaps._tcp");
    // all four fields in the content
    let whole = record("s1", "SRV", "_imaps._tcp.example.org", "0 1 993 mail.example.org", None);
    assert!(matches!(cf.plan(std::slice::from_ref(&imaps), &[whole])[0], Change::Keep(_)));
    // the priority apart, as an MX record has it
    let mut apart = record("s2", "SRV", "_imaps._tcp.example.org", "1 993 mail.example.org.", None);
    apart.priority = Some(0);
    assert!(matches!(cf.plan(std::slice::from_ref(&imaps), &[apart])[0], Change::Keep(_)));
    // another port is another record: not ours, so a conflict
    let other = record("s3", "SRV", "_imaps._tcp.example.org", "0 1 143 mail.example.org", Some("someone"));
    assert!(matches!(&cf.plan(std::slice::from_ref(&imaps), &[other])[0], Change::Conflict(_, ids) if ids == &["s3"]));
}

#[test]
fn a_service_record_that_comes_with_its_fields_in_data_is_read_as_one_line() {
    let stub = Stub::new(|_| ok(&json!([{ "id": "s9", "type": "SRV", "name": "_imaps._tcp.example.org", "ttl": 3600, "priority": 0,
        "data": { "priority": 0, "weight": 1, "port": 993, "target": "mail.example.org" } }])));
    let records = client(&stub).records("z1").unwrap();
    assert_eq!(records[0].content, "0 1 993 mail.example.org");
}

#[test]
fn nothing_to_do_is_no_call_that_writes() {
    let wanted = Wanted::mail(&spec());
    let existing: Vec<Value> = wanted
        .records
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut value = json!({ "id": format!("r{i}"), "type": r.kind.label(), "name": r.fqdn, "content": r.value, "ttl": 3600, "comment": "azlin" });
            if r.kind == Kind::Mx {
                value["content"] = json!("mail.example.org");
                value["priority"] = json!(10);
            }
            if r.kind == Kind::Txt {
                value["content"] = json!(format!("\"{}\"", r.value));
            }
            value
        })
        .collect();
    let stub = Stub::new(move |_| ok(&json!(existing)));
    let written = client(&stub).apply("z1", &wanted.records, InTheWay::Leave).unwrap();
    assert_eq!(written.kept.len(), wanted.records.len());
    assert!(written.created.is_empty() && written.conflicts.is_empty());
    assert!(stub.calls().iter().all(|c| c.method == Method::Get), "a second run writes nothing");
}

#[test]
fn the_mail_exchanger_of_somebody_else_goes_only_with_a_move_of_the_mail_and_then_in_one_batch() {
    let mx = wanted_of(Role::MailExchanger);
    let theirs = json!([{ "id": "m2", "type": "MX", "name": "example.org", "content": "aspmx.l.google.com", "priority": 1, "ttl": 3600 }]);
    let stub = Stub::new(move |call| if call.method == Method::Get { ok(&theirs) } else { ok(&json!({})) });
    for how in [InTheWay::Leave, InTheWay::Replace] {
        let left = client(&stub).apply("z1", std::slice::from_ref(&mx), how).unwrap();
        assert_eq!((left.held, left.replaced.len()), (vec!["MX example.org".to_string()], 0), "{how:?}: the mail stays at Google");
    }
    let agreed = client(&stub).apply("z1", std::slice::from_ref(&mx), InTheWay::LeaveAndMoveMail).unwrap();
    assert_eq!((agreed.conflicts, agreed.held.len(), agreed.replaced.len()), (vec!["MX example.org".to_string()], 0, 0), "a record that a button replaces");
    assert!(stub.calls().iter().all(|c| c.method == Method::Get), "nothing was written, nothing was deleted");
    let replaced = client(&stub).apply("z1", &[mx], InTheWay::ReplaceAndMoveMail).unwrap();
    assert_eq!(replaced.replaced, vec!["MX example.org"]);
    let batch = stub.calls().into_iter().find(|c| c.method == Method::Post).unwrap();
    let body: Value = serde_json::from_slice(&batch.body).unwrap();
    assert_eq!(body["deletes"], json!([{ "id": "m2" }]));
    assert_eq!(body["posts"].as_array().unwrap().len(), 1, "the delete and the new record are in the same call");
}

#[test]
fn a_long_plan_is_sent_in_batches_of_at_most_a_hundred_operations() {
    let many: Vec<Expected> = (0..250u32)
        .map(|n| Expected {
            role: Role::Address,
            name: format!("h{n}"),
            fqdn: format!("h{n}.example.org"),
            kind: Kind::A,
            value: format!("203.0.113.{}", n % 250),
            need: crate::dns_records::Need::Required,
            ttl: 300,
            state: crate::dns_records::State::Waiting,
        })
        .collect();
    let stub = Stub::new(|call| if call.method == Method::Get { ok(&json!([])) } else { ok(&json!({})) });
    client(&stub).apply("z1", &many, InTheWay::Leave).unwrap();
    let sizes: Vec<usize> =
        stub.calls().iter().filter(|c| c.method == Method::Post).map(|c| serde_json::from_slice::<Value>(&c.body).unwrap()["posts"].as_array().unwrap().len()).collect();
    assert_eq!(sizes, vec![100, 100, 50]);
}

#[test]
fn the_undo_removes_only_what_azlin_wrote() {
    let existing = json!([
        { "id": "a", "type": "TXT", "name": "x.example.org", "content": "\"v\"", "ttl": 1, "comment": "azlin" },
        { "id": "b", "type": "TXT", "name": "y.example.org", "content": "\"v\"", "ttl": 1, "comment": "my own note" },
        { "id": "c", "type": "A", "name": "z.example.org", "content": "203.0.113.1", "ttl": 1 },
        { "id": "d", "type": "MX", "name": "example.org", "content": "mail.example.org", "priority": 10, "ttl": 1, "comment": "azlin: mail" },
    ]);
    let stub = Stub::new(move |call| if call.method == Method::Get { ok(&existing) } else { ok(&json!({})) });
    assert_eq!(client(&stub).remove_ours("z1").unwrap(), 2);
    let batch = stub.calls().into_iter().find(|c| c.method == Method::Post).unwrap();
    let body: Value = serde_json::from_slice(&batch.body).unwrap();
    assert_eq!(body["deletes"], json!([{ "id": "a" }, { "id": "d" }]));
    assert!(body["posts"].as_array().unwrap().is_empty());
}

#[test]
fn the_three_writers_take_the_same_list_and_say_what_the_user_does_next() {
    let wanted = Wanted::mail(&spec());
    let rows = RowsWriter.write(&wanted).unwrap();
    assert_eq!(rows.kind, WriterKind::Rows);
    let Handoff::CopyRows { rows: list, zone_text } = &rows.handoff else { panic!("rows") };
    assert_eq!(list.len(), wanted.records.len());
    assert!(zone_text.contains("IN MX 10 mail.example.org"));
    // a zone that is not on this token, and one that is not active yet
    let none = Stub::new(|_| ok(&json!([])));
    let cf = client(&none);
    let writer = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave };
    assert_eq!(writer.kind(), WriterKind::Cloudflare);
    assert_eq!(writer.write(&wanted).unwrap_err().key, "azworkspace-cf-no-zone");
    let pending = Stub::new(|_| ok(&json!([{ "id": "z1", "name": "example.org", "status": "pending", "name_servers": [] }])));
    let cf = client(&pending);
    let error = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("status")), ("azworkspace-cf-zone-pending", Some("pending")));
}
