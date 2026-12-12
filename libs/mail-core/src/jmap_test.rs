//! The JMAP client against scripted servers: what it sends, and what it makes of the answers.

use std::{collections::VecDeque, sync::Mutex};

use serde_json::json;

use super::*;

/// A server that answers what it is told to, in order, and keeps what it was asked.
struct Script {
    asked: Mutex<Vec<HttpCall>>,
    replies: Mutex<VecDeque<Result<HttpReply, String>>>,
}

impl Script {
    fn new(replies: Vec<Result<HttpReply, String>>) -> Arc<Script> {
        Arc::new(Script {
            asked: Mutex::new(Vec::new()),
            replies: Mutex::new(replies.into()),
        })
    }

    fn asked(&self) -> Vec<HttpCall> {
        self.asked.lock().unwrap().clone()
    }
}

impl Transport for Script {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.clone());
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(String::from("the script has no more answers")))
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply {
        status,
        headers: Vec::new(),
        body: serde_json::to_vec(body).unwrap(),
    })
}

fn redirect(to: &str) -> Result<HttpReply, String> {
    Ok(HttpReply {
        status: 307,
        headers: vec![(String::from("location"), to.to_string())],
        body: Vec::new(),
    })
}

fn session_document() -> Value {
    json!({
        "capabilities": {
            "urn:ietf:params:jmap:core": {
                "maxObjectsInGet": 100, "maxObjectsInSet": 50, "maxCallsInRequest": 8, "maxSizeUpload": 1000
            },
            "urn:ietf:params:jmap:mail": {},
            "urn:ietf:params:jmap:submission": {}
        },
        "accounts": {
            "a1": { "name": "ada@example.org", "isPersonal": true,
                    "accountCapabilities": { "urn:ietf:params:jmap:mail": {}, "urn:ietf:params:jmap:submission": {} } }
        },
        "primaryAccounts": { "urn:ietf:params:jmap:mail": "a1", "urn:ietf:params:jmap:submission": "a1" },
        "username": "ada@example.org",
        "apiUrl": "https://mail.example.org/jmap/",
        "downloadUrl": "https://mail.example.org/jmap/download/{accountId}/{blobId}/{name}?accept={type}",
        "uploadUrl": "https://mail.example.org/jmap/upload/{accountId}/",
        "eventSourceUrl": "https://mail.example.org/jmap/eventsource/?types={types}",
        "state": "s-1"
    })
}

fn credentials() -> Credentials {
    Credentials::basic("ada@example.org", Secret::new(String::from("hunter2-password")))
}

/// A client whose first answers are the session and then `more`.
fn client(more: Vec<Result<HttpReply, String>>) -> (Jmap, Arc<Script>) {
    let mut replies = vec![reply(200, &session_document())];
    replies.extend(more);
    let script = Script::new(replies);
    let jmap = Jmap::connect(script.clone(), "https://mail.example.org/.well-known/jmap", &credentials()).unwrap();
    (jmap, script)
}

fn answer(calls: Vec<(&str, Value)>) -> Result<HttpReply, String> {
    let responses: Vec<Value> = calls
        .into_iter()
        .enumerate()
        .map(|(i, (name, args))| json!([name, args, format!("c{i}")]))
        .collect();
    reply(200, &json!({ "methodResponses": responses, "sessionState": "s-1" }))
}

fn request_body(call: &HttpCall) -> Value {
    serde_json::from_slice(&call.body).unwrap()
}

#[test]
fn the_session_says_where_the_mail_is_and_what_the_server_takes() {
    let session = Session::parse(&session_document()).unwrap();
    assert_eq!(session.mail_account, "a1");
    assert_eq!(session.submission_account.as_deref(), Some("a1"));
    assert_eq!(session.api_url, "https://mail.example.org/jmap/");
    assert_eq!((session.max_objects_in_get, session.max_objects_in_set, session.max_calls_in_request), (100, 50, 8));
    assert_eq!(session.max_upload, 1000);
    assert!(session.event_source_url.is_some());
}

#[test]
fn a_server_without_mail_is_no_mail_server() {
    let mut document = session_document();
    document["capabilities"].as_object_mut().unwrap().remove(MAIL);
    assert_eq!(Session::parse(&document), Err(JmapError::NoMail));
    assert!(matches!(Session::parse(&json!({})), Err(JmapError::Protocol(_))));
}

#[test]
fn without_a_primary_account_the_first_with_mail_is_the_one() {
    let mut document = session_document();
    document.as_object_mut().unwrap().remove("primaryAccounts");
    let session = Session::parse(&document).unwrap();
    assert_eq!(session.mail_account, "a1");
}

#[test]
fn the_well_known_address_leaves_out_the_default_port() {
    assert_eq!(well_known_url("mail.example.org", 443, true), "https://mail.example.org/.well-known/jmap");
    assert_eq!(well_known_url("mail.example.org", 8443, true), "https://mail.example.org:8443/.well-known/jmap");
    assert_eq!(well_known_url("127.0.0.1", 8080, false), "http://127.0.0.1:8080/.well-known/jmap");
    assert_eq!(well_known_url("::1", 8080, false), "http://[::1]:8080/.well-known/jmap");
}

#[test]
fn the_session_is_found_through_a_redirect_with_the_sign_in_and_nowhere_else() {
    let script = Script::new(vec![
        redirect("/jmap/session"),
        reply(200, &session_document()),
    ]);
    let jmap = Jmap::connect(script.clone(), "https://mail.example.org/.well-known/jmap", &credentials()).unwrap();
    assert_eq!(jmap.session_url(), "https://mail.example.org/jmap/session");
    let asked = script.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].url, "https://mail.example.org/jmap/session");
    // user:password in base64
    assert!(asked.iter().all(|c| c.headers.iter().any(|(k, v)| k == "Authorization" && v == "Basic YWRhQGV4YW1wbGUub3JnOmh1bnRlcjItcGFzc3dvcmQ=")));
}

#[test]
fn a_redirect_to_an_address_that_is_not_encrypted_is_not_followed() {
    let script = Script::new(vec![redirect("http://elsewhere.example.net/jmap/session")]);
    let refused = Jmap::connect(script.clone(), "https://mail.example.org/.well-known/jmap", &credentials()).unwrap_err();
    assert!(matches!(refused, JmapError::Protocol(ref why) if why.contains("not encrypted")), "{refused}");
    assert_eq!(script.asked().len(), 1, "the sign-in did not go there");
}

#[test]
fn a_redirect_that_never_ends_is_cut_off() {
    let replies = (0..10).map(|_| redirect("/loop")).collect();
    let refused = Jmap::connect(Script::new(replies), "https://mail.example.org/.well-known/jmap", &credentials()).unwrap_err();
    assert!(matches!(refused, JmapError::Protocol(ref why) if why.contains("redirects")), "{refused}");
}

#[test]
fn a_server_on_this_computer_may_speak_plain_http_and_no_other() {
    let mut document = session_document();
    for key in ["apiUrl", "downloadUrl", "uploadUrl", "eventSourceUrl"] {
        document[key] = json!(format!("http://127.0.0.1:8080/jmap/{key}"));
    }
    let script = Script::new(vec![reply(200, &document)]);
    assert!(Jmap::connect(script, "http://127.0.0.1:8080/.well-known/jmap", &credentials()).is_ok());
    let script = Script::new(vec![reply(200, &session_document())]);
    assert!(Jmap::connect(script.clone(), "http://mail.example.org/.well-known/jmap", &credentials()).is_err());
    assert!(script.asked().is_empty(), "nothing was sent to it");
}

#[test]
fn a_session_that_names_an_unencrypted_api_is_refused() {
    let mut document = session_document();
    document["apiUrl"] = json!("http://mail.example.org/jmap/");
    let refused = Jmap::connect(Script::new(vec![reply(200, &document)]), "https://mail.example.org/.well-known/jmap", &credentials())
        .unwrap_err();
    assert!(matches!(refused, JmapError::Protocol(_)), "{refused}");
}

#[test]
fn the_answers_of_the_server_to_a_wrong_sign_in_and_to_no_server_are_told_apart() {
    let auth = Jmap::connect(
        Script::new(vec![reply(401, &json!({ "detail": "wrong password" }))]),
        "https://mail.example.org/.well-known/jmap",
        &credentials(),
    )
    .unwrap_err();
    assert_eq!(auth, JmapError::Auth(String::from("wrong password")));
    let none = Jmap::connect(Script::new(vec![reply(404, &json!({}))]), "https://mail.example.org/.well-known/jmap", &credentials())
        .unwrap_err();
    assert!(matches!(none, JmapError::Status(404, _)), "{none}");
    let down = Jmap::connect(Script::new(vec![Err(String::from("the name did not resolve"))]), "https://mail.example.org/", &credentials())
        .unwrap_err();
    assert_eq!(down, JmapError::Http(String::from("the name did not resolve")));
}

#[test]
fn the_secret_is_not_in_what_debug_shows() {
    let (jmap, _) = client(vec![]);
    let shown = format!("{jmap:?} {:?}", credentials());
    assert!(!shown.contains("hunter2"), "{shown}");
}

#[test]
fn a_bearer_token_goes_as_a_bearer_token() {
    let script = Script::new(vec![reply(200, &session_document())]);
    Jmap::connect(
        script.clone(),
        "https://mail.example.org/.well-known/jmap",
        &Credentials::bearer(Secret::new(String::from("tok-123"))),
    )
    .unwrap();
    assert!(script.asked()[0].headers.iter().any(|(k, v)| k == "Authorization" && v == "Bearer tok-123"));
}

#[test]
fn a_request_numbers_its_calls_and_an_error_answer_is_the_methods_error() {
    let (jmap, script) = client(vec![answer(vec![
        ("Mailbox/get", json!({ "accountId": "a1", "state": "m1", "list": [], "notFound": [] })),
        ("error", json!({ "type": "unknownMethod", "description": "no such thing" })),
    ])]);
    let responses = jmap
        .call(&[CORE, MAIL], &[("Mailbox/get", json!({})), ("Nonsense/get", json!({}))])
        .unwrap();
    assert!(responses.args(0).is_ok());
    assert_eq!(
        responses.args(1).unwrap_err(),
        JmapError::Method { kind: String::from("unknownMethod"), description: String::from("no such thing") }
    );
    let sent = request_body(&script.asked()[1]);
    assert_eq!(sent["using"], json!([CORE, MAIL]));
    assert_eq!(sent["methodCalls"][1][2], "c1");
    assert_eq!(script.asked()[1].url, "https://mail.example.org/jmap/");
}

#[test]
fn more_calls_than_the_server_takes_are_not_sent() {
    let (jmap, script) = client(vec![]);
    let calls: Vec<(&str, Value)> = (0..9).map(|_| ("Mailbox/get", json!({}))).collect();
    assert!(matches!(jmap.call(&[CORE], &calls), Err(JmapError::Protocol(_))));
    assert_eq!(script.asked().len(), 1);
}

#[test]
fn mailboxes_come_with_their_roles_and_counts() {
    let (jmap, _) = client(vec![answer(vec![(
        "Mailbox/get",
        json!({ "state": "m7", "list": [
            { "id": "mb1", "name": "Inbox", "parentId": null, "role": "inbox", "totalEmails": 5, "unreadEmails": 2 },
            { "id": "mb2", "name": "Receipts", "parentId": "mb1", "role": null, "totalEmails": 0, "unreadEmails": 0 }
        ] }),
    )])]);
    let (boxes, state) = jmap.mailboxes().unwrap();
    assert_eq!(state, "m7");
    assert_eq!(boxes[0].role.as_deref(), Some("inbox"));
    assert_eq!((boxes[0].total, boxes[0].unread), (5, 2));
    assert_eq!(boxes[1].parent_id.as_deref(), Some("mb1"));
    assert_eq!(mailbox_path(&boxes, "mb2").as_deref(), Some("Inbox/Receipts"));
    assert_eq!(mailbox_path(&boxes, "nope"), None);
}

#[test]
fn a_slash_inside_a_mailbox_name_does_not_make_a_level() {
    let boxes = vec![Mailbox {
        id: String::from("m"),
        name: String::from("A/B"),
        parent_id: None,
        role: None,
        total: 0,
        unread: 0,
    }];
    assert_eq!(mailbox_path(&boxes, "m").as_deref(), Some("A\u{2215}B"));
}

#[test]
fn emails_are_asked_for_in_chunks_the_server_takes() {
    let ids: Vec<String> = (0..250).map(|n| format!("e{n}")).collect();
    let email = |id: &str| json!({ "id": id, "blobId": format!("b-{id}"), "threadId": "t", "mailboxIds": { "mb1": true },
                                   "keywords": { "$seen": true, "$flagged": false }, "receivedAt": "2026-12-07T10:20:30Z", "size": 321 });
    let chunk = |range: std::ops::Range<usize>, state: &str| {
        answer(vec![(
            "Email/get",
            json!({ "state": state, "list": range.map(|n| email(&format!("e{n}"))).collect::<Vec<_>>(), "notFound": [] }),
        )])
    };
    // maxObjectsInGet is 100 in the session: three requests.
    let (jmap, script) = client(vec![chunk(0..100, "x1"), chunk(100..200, "x2"), chunk(200..250, "x3")]);
    let (found, missing, state) = jmap.emails(&ids).unwrap();
    assert_eq!(found.len(), 250);
    assert!(missing.is_empty());
    assert_eq!(state, "x3");
    assert_eq!(script.asked().len(), 4);
    let first = &found[0];
    assert_eq!(first.blob_id, "b-e0");
    assert!(first.keywords.contains("$seen") && !first.keywords.contains("$flagged"), "a false keyword is none");
    assert_eq!(first.received, 1_796_638_830);
    assert_eq!(first.size, 321);
    assert_eq!(first.mailboxes.iter().collect::<Vec<_>>(), vec!["mb1"]);
}

#[test]
fn changes_are_read_page_after_page_and_a_lost_state_is_its_own_error() {
    let page = |created: &[&str], updated: &[&str], destroyed: &[&str], new_state: &str, more: bool| {
        answer(vec![(
            "Email/changes",
            json!({ "created": created, "updated": updated, "destroyed": destroyed, "newState": new_state, "hasMoreChanges": more }),
        )])
    };
    let (jmap, script) = client(vec![
        page(&["a"], &["b"], &[], "s2", true),
        page(&["c"], &[], &["d"], "s3", false),
    ]);
    let changes = jmap.email_changes("s1").unwrap();
    assert_eq!(changes.created, vec!["a", "c"]);
    assert_eq!(changes.updated, vec!["b"]);
    assert_eq!(changes.destroyed, vec!["d"]);
    assert_eq!(changes.new_state, "s3");
    // The second page asks from where the first ended.
    assert_eq!(request_body(&script.asked()[2])["methodCalls"][0][1]["sinceState"], "s2");

    let (jmap, _) = client(vec![answer(vec![("error", json!({ "type": "cannotCalculateChanges" }))])]);
    assert!(jmap.email_changes("old").unwrap_err().is_method("cannotCalculateChanges"));
}

#[test]
fn a_page_that_does_not_advance_is_an_error_and_no_endless_loop() {
    let (jmap, _) = client(vec![answer(vec![(
        "Email/changes",
        json!({ "created": [], "updated": [], "destroyed": [], "newState": "s1", "hasMoreChanges": true }),
    )])]);
    assert!(matches!(jmap.email_changes("s1"), Err(JmapError::Protocol(_))));
}

#[test]
fn keywords_moves_and_deletes_are_patches_of_the_emails() {
    let ok = || answer(vec![("Email/set", json!({ "updated": { "e1": null }, "destroyed": ["e1"] }))]);
    let (jmap, script) = client(vec![ok(), ok(), ok(), ok()]);
    let ids = vec![String::from("e1")];
    jmap.set_keyword(&ids, "$seen", true).unwrap();
    jmap.set_keyword(&ids, "$flagged", false).unwrap();
    jmap.move_emails(&ids, "mb1", "mb2").unwrap();
    jmap.destroy_emails(&ids).unwrap();
    let asked = script.asked();
    assert_eq!(request_body(&asked[1])["methodCalls"][0][1]["update"]["e1"], json!({ "keywords/$seen": true }));
    assert_eq!(request_body(&asked[2])["methodCalls"][0][1]["update"]["e1"], json!({ "keywords/$flagged": null }));
    assert_eq!(
        request_body(&asked[3])["methodCalls"][0][1]["update"]["e1"],
        json!({ "mailboxIds/mb1": null, "mailboxIds/mb2": true })
    );
    assert_eq!(request_body(&asked[4])["methodCalls"][0][1]["destroy"], json!(["e1"]));
}

#[test]
fn an_update_the_server_refuses_is_an_error_with_its_reason() {
    let (jmap, _) = client(vec![answer(vec![(
        "Email/set",
        json!({ "notUpdated": { "e1": { "type": "forbidden", "description": "you may not" } } }),
    )])]);
    let refused = jmap.set_keyword(&[String::from("e1")], "$seen", true).unwrap_err();
    assert_eq!(
        refused,
        JmapError::Method { kind: String::from("forbidden"), description: String::from("you may not") }
    );
}

#[test]
fn a_blob_is_uploaded_to_the_account_and_downloaded_by_its_id() {
    let (jmap, script) = client(vec![
        reply(201, &json!({ "accountId": "a1", "blobId": "b-up", "type": "message/rfc822", "size": 5 })),
        Ok(HttpReply { status: 200, headers: Vec::new(), body: b"Subject: x\r\n\r\nhi\r\n".to_vec() }),
    ]);
    assert_eq!(jmap.upload(b"hello", "message/rfc822").unwrap(), "b-up");
    assert_eq!(jmap.download("b/1 2", 1 << 20).unwrap(), b"Subject: x\r\n\r\nhi\r\n");
    let asked = script.asked();
    assert_eq!(asked[1].url, "https://mail.example.org/jmap/upload/a1/");
    assert_eq!(asked[1].content_type, "message/rfc822");
    // The name and type are escaped, the id too.
    assert_eq!(
        asked[2].url,
        "https://mail.example.org/jmap/download/a1/b%2F1%202/message.eml?accept=message%2Frfc822"
    );
}

#[test]
fn a_message_bigger_than_the_upload_limit_is_not_sent() {
    let (jmap, script) = client(vec![]);
    let refused = jmap.upload(&vec![0u8; 1001], "message/rfc822").unwrap_err();
    assert!(matches!(refused, JmapError::Protocol(ref why) if why.contains("1001")), "{refused}");
    assert_eq!(script.asked().len(), 1);
}

#[test]
fn sending_uploads_files_a_draft_and_submits_it_with_the_envelope() {
    let (jmap, script) = client(vec![
        reply(201, &json!({ "blobId": "b-up" })),
        answer(vec![
            ("Email/import", json!({ "created": { "d1": { "id": "e-new" } } })),
            ("EmailSubmission/set", json!({ "created": { "s1": { "id": "sub1" } } })),
        ]),
    ]);
    let id = jmap
        .send_message(
            b"Subject: hi\r\n\r\nhi\r\n",
            "id1",
            "ada@example.org",
            &[String::from("ben@example.net"), String::from("secret@example.com")],
            "mb-drafts",
            Some("mb-sent"),
        )
        .unwrap();
    assert_eq!(id, "e-new");
    let body = request_body(&script.asked()[2]);
    assert_eq!(body["using"], json!([CORE, MAIL, SUBMISSION]));
    let import = &body["methodCalls"][0][1]["emails"]["d1"];
    assert_eq!(import["blobId"], "b-up");
    assert_eq!(import["mailboxIds"], json!({ "mb-drafts": true }));
    assert_eq!(import["keywords"], json!({ "$draft": true, "$seen": true }));
    let submission = &body["methodCalls"][1][1];
    assert_eq!(submission["create"]["s1"]["emailId"], "#d1");
    assert_eq!(submission["create"]["s1"]["identityId"], "id1");
    assert_eq!(
        submission["create"]["s1"]["envelope"],
        json!({ "mailFrom": { "email": "ada@example.org" },
                "rcptTo": [{ "email": "ben@example.net" }, { "email": "secret@example.com" }] })
    );
    assert_eq!(
        submission["onSuccessUpdateEmail"]["#s1"],
        json!({ "keywords/$draft": null, "mailboxIds/mb-drafts": null, "mailboxIds/mb-sent": true })
    );
}

#[test]
fn a_submission_the_server_refuses_says_why() {
    let (jmap, _) = client(vec![
        reply(201, &json!({ "blobId": "b-up" })),
        answer(vec![
            ("Email/import", json!({ "created": { "d1": { "id": "e-new" } } })),
            (
                "EmailSubmission/set",
                json!({ "notCreated": { "s1": { "type": "forbiddenFrom", "description": "not your address" } } }),
            ),
        ]),
    ]);
    let refused = jmap
        .send_message(b"x", "id1", "mallory@example.org", &[String::from("ben@example.net")], "mb-drafts", None)
        .unwrap_err();
    assert!(refused.is_method("forbiddenFrom"), "{refused}");
}

#[test]
fn identities_are_the_senders_the_server_allows() {
    let (jmap, _) = client(vec![answer(vec![(
        "Identity/get",
        json!({ "list": [{ "id": "id1", "name": "Ada", "email": "ada@example.org" }] }),
    )])]);
    let identities = jmap.identities().unwrap();
    assert_eq!(identities, vec![Identity { id: String::from("id1"), name: String::from("Ada"), email: String::from("ada@example.org") }]);
}

#[test]
fn keywords_and_imap_flags_name_each_other() {
    for (keyword, flag) in [("$seen", "\\Seen"), ("$flagged", "\\Flagged"), ("$draft", "\\Draft"), ("$answered", "\\Answered"), ("$junk", "$junk")] {
        assert_eq!(flag_of_keyword(keyword), flag);
        assert_eq!(keyword_of_flag(flag).as_deref(), Some(keyword));
    }
    assert_eq!(keyword_of_flag("\\Recent"), None);
    assert_eq!(keyword_of_flag("\\Deleted"), None);
    assert_eq!(keyword_of_flag("\\Unknown"), None);
    assert_eq!(keyword_of_flag("$Forwarded").as_deref(), Some("$forwarded"));
}

#[test]
fn a_template_is_filled_with_escaped_values() {
    assert_eq!(
        expand("https://h/{accountId}/{blobId}/{name}", &[("accountId", "a1"), ("blobId", "x y"), ("name", "ä.eml")]),
        "https://h/a1/x%20y/%C3%A4.eml"
    );
}

// ---- the hand-over of a mail by JMAP ----

mod submitting {
    use super::*;
    use crate::{
        account::{AuthKind, Protocol, Security, Server},
        jmap_submit::{sends_by_jmap, submit, JmapLink},
        submit::SubmitFailure,
    };

    fn account(smtp_host: &str) -> crate::account::Account {
        crate::account::Account {
            id: String::from("ada@example.org"),
            email: String::from("ada@example.org"),
            name: String::new(),
            username: String::from("ada@example.org"),
            imap: Server { host: String::from("mail.example.org"), port: 443 },
            smtp: Server { host: smtp_host.to_string(), port: if smtp_host.is_empty() { 0 } else { 587 } },
            security: Security::Tls,
            auth: AuthKind::Password,
            folder: None,
            azlin: None,
            protocol: Protocol::Jmap { session_url: String::new() },
        }
    }

    fn mailboxes() -> Result<HttpReply, String> {
        answer(vec![(
            "Mailbox/get",
            json!({ "state": "m", "list": [
                { "id": "mb-in", "name": "Inbox", "parentId": null, "role": "inbox", "totalEmails": 0, "unreadEmails": 0 },
                { "id": "mb-dr", "name": "Drafts", "parentId": null, "role": "drafts", "totalEmails": 0, "unreadEmails": 0 },
                { "id": "mb-se", "name": "Sent", "parentId": null, "role": "sent", "totalEmails": 0, "unreadEmails": 0 }
            ] }),
        )])
    }

    fn identities() -> Result<HttpReply, String> {
        answer(vec![(
            "Identity/get",
            json!({ "list": [{ "id": "id-other", "name": "O", "email": "other@example.org" },
                             { "id": "id1", "name": "Ada", "email": "Ada@Example.org" }] }),
        )])
    }

    fn run(replies: Vec<Result<HttpReply, String>>) -> (Result<Vec<micromail::RecipientOutcome>, SubmitFailure>, Arc<Script>) {
        let mut all = vec![reply(200, &session_document())];
        all.extend(replies);
        let script = Script::new(all);
        let link = JmapLink(script.clone());
        let result = submit(
            &account(""),
            Some(&link),
            Some(&Secret::new(String::from("pw"))),
            "ada@example.org",
            &[String::from("ben@example.net")],
            b"Subject: hi\r\n\r\nhi\r\n",
        );
        (result, script)
    }

    #[test]
    fn a_jmap_account_without_an_smtp_server_sends_by_jmap() {
        assert!(sends_by_jmap(&account("")));
        assert!(!sends_by_jmap(&account("smtp.example.org")));
        let imap = crate::account::Account { protocol: Protocol::Imap, ..account("") };
        assert!(!sends_by_jmap(&imap));
    }

    #[test]
    fn the_message_goes_by_the_identity_of_the_sender_and_every_recipient_is_accepted() {
        let (result, script) = run(vec![
            identities(),
            mailboxes(),
            reply(201, &json!({ "blobId": "b1" })),
            answer(vec![
                ("Email/import", json!({ "created": { "d1": { "id": "e1" } } })),
                ("EmailSubmission/set", json!({ "created": { "s1": { "id": "sub" } } })),
            ]),
        ]);
        let outcomes = result.unwrap();
        assert_eq!(outcomes.len(), 1);
        assert!(matches!(outcomes[0].status, micromail::RecipientStatus::Accepted { .. }));
        let body = request_body(script.asked().last().unwrap());
        // The identity whose address is the sender's (in any case), and the Drafts and Sent mailboxes by role.
        assert_eq!(body["methodCalls"][1][1]["create"]["s1"]["identityId"], "id1");
        assert_eq!(body["methodCalls"][0][1]["emails"]["d1"]["mailboxIds"], json!({ "mb-dr": true }));
        assert_eq!(
            body["methodCalls"][1][1]["onSuccessUpdateEmail"]["#s1"]["mailboxIds/mb-se"],
            json!(true)
        );
    }

    #[test]
    fn a_message_the_server_refuses_is_refused_for_every_recipient_with_the_reason() {
        let (result, _) = run(vec![
            identities(),
            mailboxes(),
            reply(201, &json!({ "blobId": "b1" })),
            answer(vec![
                ("Email/import", json!({ "created": { "d1": { "id": "e1" } } })),
                (
                    "EmailSubmission/set",
                    json!({ "notCreated": { "s1": { "type": "forbiddenFrom", "description": "not your address" } } }),
                ),
            ]),
        ]);
        let outcomes = result.unwrap();
        match &outcomes[0].status {
            micromail::RecipientStatus::Rejected { reply, .. } => {
                assert!(format!("{reply:?}").contains("not your address"), "{reply:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_server_that_is_down_is_tried_again_and_a_refused_sign_in_waits_for_the_user() {
        let (down, _) = run(vec![identities(), mailboxes(), Err(String::from("connection reset"))]);
        assert!(matches!(down, Err(SubmitFailure::Unreachable(_))), "{down:?}");
        let (busy, _) = run(vec![
            identities(),
            mailboxes(),
            reply(201, &json!({ "blobId": "b1" })),
            reply(503, &json!({})),
        ]);
        assert!(matches!(busy, Err(SubmitFailure::Unreachable(_))), "{busy:?}");
        let script = Script::new(vec![reply(401, &json!({ "detail": "wrong password" }))]);
        let refused = submit(
            &account(""),
            Some(&JmapLink(script)),
            Some(&Secret::new(String::from("pw"))),
            "ada@example.org",
            &[String::from("ben@example.net")],
            b"x",
        );
        assert!(matches!(refused, Err(SubmitFailure::Waits(ref why)) if why.contains("wrong password")), "{refused:?}");
    }

    #[test]
    fn without_a_client_or_a_secret_the_mail_waits() {
        let secret = Secret::new(String::from("pw"));
        let link = JmapLink(Script::new(vec![]));
        let to = [String::from("ben@example.net")];
        let no_link = submit(&account(""), None, Some(&secret), "ada@example.org", &to, b"x");
        assert!(matches!(no_link, Err(SubmitFailure::Waits(_))), "{no_link:?}");
        let no_secret = submit(&account(""), Some(&link), None, "ada@example.org", &to, b"x");
        assert!(matches!(no_secret, Err(SubmitFailure::Waits(_))), "{no_secret:?}");
        let empty = submit(&account(""), Some(&link), Some(&Secret::new(String::new())), "ada@example.org", &to, b"x");
        assert!(matches!(empty, Err(SubmitFailure::Waits(_))), "{empty:?}");
    }
}

#[test]
fn a_session_with_sieve_names_the_account_and_one_without_has_none() {
    let mut document = session_document();
    assert_eq!(Session::parse(&document).unwrap().sieve_account, None);
    document["capabilities"].as_object_mut().unwrap().insert(SIEVE.to_string(), json!({ "maxSizeScript": 100000 }));
    document["accounts"]["a1"]["accountCapabilities"].as_object_mut().unwrap().insert(SIEVE.to_string(), json!({}));
    document["primaryAccounts"].as_object_mut().unwrap().insert(SIEVE.to_string(), json!("a1"));
    assert_eq!(Session::parse(&document).unwrap().sieve_account.as_deref(), Some("a1"));
}

#[test]
fn a_sieve_script_is_uploaded_made_and_activated_or_replaced() {
    let mut document = session_document();
    document["capabilities"].as_object_mut().unwrap().insert(SIEVE.to_string(), json!({}));
    document["primaryAccounts"].as_object_mut().unwrap().insert(SIEVE.to_string(), json!("a1"));
    let with_sieve = |more: Vec<Result<HttpReply, String>>| {
        let mut replies = vec![reply(200, &document)];
        replies.extend(more);
        let script = Script::new(replies);
        let jmap = Jmap::connect(script.clone(), "https://mail.example.org/.well-known/jmap", &credentials()).unwrap();
        (jmap, script)
    };
    // New: upload, the list (none of the name), the set with the activation.
    let (jmap, script) = with_sieve(vec![
        reply(201, &json!({ "blobId": "b-sieve" })),
        answer(vec![("SieveScript/get", json!({ "list": [{ "id": "other", "name": "other", "isActive": false, "blobId": "x" }] }))]),
        answer(vec![("SieveScript/set", json!({ "created": { "s1": { "id": "sv1" } } }))]),
    ]);
    assert_eq!(jmap.put_sieve_script("azlin-rules", "keep;").unwrap(), "sv1");
    let set = request_body(&script.asked()[3]);
    assert_eq!(set["methodCalls"][0][1]["create"]["s1"], json!({ "name": "azlin-rules", "blobId": "b-sieve" }));
    assert_eq!(set["methodCalls"][0][1]["onSuccessActivateScript"], "#s1");
    assert_eq!(script.asked()[1].content_type, "application/sieve");
    // Existing: the same name is updated, not made twice.
    let (jmap, script) = with_sieve(vec![
        reply(201, &json!({ "blobId": "b2" })),
        answer(vec![("SieveScript/get", json!({ "list": [{ "id": "sv1", "name": "azlin-rules", "isActive": true, "blobId": "b1" }] }))]),
        answer(vec![("SieveScript/set", json!({ "updated": { "sv1": null } }))]),
    ]);
    assert_eq!(jmap.put_sieve_script("azlin-rules", "keep;").unwrap(), "sv1");
    let set = request_body(&script.asked()[3]);
    assert_eq!(set["methodCalls"][0][1]["update"]["sv1"], json!({ "blobId": "b2" }));
    assert_eq!(set["methodCalls"][0][1]["onSuccessActivateScript"], "sv1");
    // A script the server refuses is its error, with the reason.
    let (jmap, _) = with_sieve(vec![
        reply(201, &json!({ "blobId": "b3" })),
        answer(vec![("SieveScript/get", json!({ "list": [] }))]),
        answer(vec![("SieveScript/set", json!({ "notCreated": { "s1": { "type": "invalidSieve", "description": "line 3: unknown command" } } }))]),
    ]);
    let refused = jmap.put_sieve_script("azlin-rules", "nonsense").unwrap_err();
    assert!(refused.is_method("invalidSieve"), "{refused}");
    // No Sieve: no call.
    let (jmap, script) = client(vec![]);
    assert!(jmap.put_sieve_script("x", "keep;").is_err());
    assert_eq!(script.asked().len(), 1);
    assert!(jmap.sieve_scripts().unwrap().is_empty());
}

#[test]
fn an_address_is_taken_apart_and_only_https_or_this_computer_is_taken() {
    assert_eq!(
        parse_address("https://mail.example.org/jmap/eventsource/?types=Email&ping=30#x").unwrap(),
        Address {
            tls: true,
            host: String::from("mail.example.org"),
            port: 443,
            target: String::from("/jmap/eventsource/?types=Email&ping=30"),
        }
    );
    let local = parse_address("http://127.0.0.1:8080/es").unwrap();
    assert_eq!((local.tls, local.host.as_str(), local.port, local.target.as_str()), (false, "127.0.0.1", 8080, "/es"));
    let v6 = parse_address("http://[::1]:9/es").unwrap();
    assert_eq!((v6.host.as_str(), v6.port), ("::1", 9));
    assert_eq!(parse_address("https://example.org").unwrap().target, "/");
    assert!(parse_address("http://mail.example.org/es").is_err(), "the sign-in does not go over http");
    assert!(parse_address("https://example.org:0/es").is_err());
    assert!(parse_address("https://example.org:notaport/es").is_err());
    assert!(parse_address("not an address").is_err());
}

