//! A mail server that keeps its limits, and forgets the old ones at a change.

use std::{cell::RefCell, rc::Rc};

use azlin_orders::Ended;
use serde_json::Value;

use super::*;
use crate::{
    mail::Order,
    server::{
        bed::Bed,
        mail::{mail_test, Posted},
    },
    No as RootNo, Order as RootOrder,
};

const RESTART: &str = "systemctl restart stalwart.service";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
    Nothing,
    Refuses,
    /// It does what was asked, and the connection ends before the answer.
    Silent,
}

struct Stalwart {
    limits: RefCell<Value>,
    fails: RefCell<Fails>,
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, _user: u32, _login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        let call = &request["methodCalls"][0];
        let answer = match call[0].as_str().unwrap() {
            // the question after a start: does it listen again
            "x:Domain/get" => json!({ "list": [{ "id": "d1", "name": "example.org" }] }),
            "x:Jmap/get" => json!({ "list": [*self.limits.borrow()] }),
            "x:Jmap/set" if *self.fails.borrow() == Fails::Refuses => json!({ "notUpdated": { "singleton": { "type": "forbidden" } } }),
            "x:Jmap/set" => {
                *self.limits.borrow_mut() = call[1]["update"]["singleton"].clone();
                if *self.fails.borrow() == Fails::Silent {
                    return Posted::NotKnown;
                }
                json!({ "updated": { "singleton": null } })
            }
            other => panic!("{other} was not expected"),
        };
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": [[call[0], answer, call[2]]] }).to_string().into_bytes()))
    }
}

fn limits(messages: &Value, bytes: &Value) -> Value {
    json!({ "maxUploadCount": messages, "uploadQuota": bytes })
}

/// The ones of a new mail server.
fn usual() -> Value {
    limits(&json!(1000), &json!(50_000_000))
}

fn raised() -> Value {
    limits(&json!(1_000_000), &json!(1_000_000_000_000_u64))
}

fn bed(name: &str, limits: Value) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart { limits: RefCell::new(limits), fails: RefCell::new(Fails::Nothing) });
    mail_test::with(&bed, Box::new(stalwart.clone()));
    (bed, stalwart)
}

fn give(bed: &Bed, uploads: Uploads) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::SetUploads { uploads }))
}

fn done(uploads: Uploads) -> Ended<crate::Done, RootNo> {
    Ended::Done(crate::Done::Mail(Done::Uploads(uploads)))
}

#[test]
fn the_limits_go_up_and_come_back() {
    let (bed, stalwart) = bed("uploads", usual());
    assert_eq!(give(&bed, Uploads::Many), done(Uploads::Many));
    assert_eq!((stalwart.limits.borrow().clone(), bed.called(RESTART)), (raised(), 1));
    // a second time changes nothing, and the ones from before are still known
    assert_eq!(give(&bed, Uploads::Many), done(Uploads::Many));
    assert_eq!(bed.called(RESTART), 1);
    assert_eq!(give(&bed, Uploads::Usual), done(Uploads::Usual));
    assert_eq!((stalwart.limits.borrow().clone(), bed.called(RESTART), bed.has(BEFORE)), (usual(), 2, false));
    assert_eq!(give(&bed, Uploads::Usual), done(Uploads::Usual));
    assert_eq!(bed.called(RESTART), 2);
}

#[test]
fn a_mail_server_without_a_limit_stays_as_it_is() {
    for (at, free) in [limits(&Value::Null, &Value::Null), json!({}), limits(&json!(5_000_000), &Value::Null)].into_iter().enumerate() {
        let (bed, stalwart) = bed(&format!("uploads-free-{at}"), free.clone());
        assert_eq!(give(&bed, Uploads::Many), done(Uploads::Many));
        assert_eq!((stalwart.limits.borrow().clone(), bed.called(RESTART), bed.has(BEFORE)), (free, 0, false));
    }
    // no limit for the messages comes back as none
    let half = limits(&Value::Null, &json!(50_000_000));
    let (bed, stalwart) = bed("uploads-half", half.clone());
    assert_eq!(give(&bed, Uploads::Many), done(Uploads::Many));
    assert_eq!(give(&bed, Uploads::Usual), done(Uploads::Usual));
    assert_eq!(*stalwart.limits.borrow(), half);
}

#[test]
fn an_order_that_broke_off_does_not_lose_the_limits_of_before() {
    let (bed, stalwart) = bed("uploads-broken", usual());
    *stalwart.fails.borrow_mut() = Fails::Refuses;
    assert_eq!(give(&bed, Uploads::Many), Ended::No(RootNo::Mail(No::Refused)));
    assert_eq!((stalwart.limits.borrow().clone(), bed.called(RESTART), bed.has(BEFORE)), (usual(), 0, false));
    *stalwart.fails.borrow_mut() = Fails::Silent;
    assert!(matches!(give(&bed, Uploads::Many), Ended::NotKnown(_)));
    *stalwart.fails.borrow_mut() = Fails::Nothing;
    bed.fail(RESTART);
    assert_eq!(give(&bed, Uploads::Usual), Ended::Stopped { why: RootNo::Mail(No::NotStarted), left: Left::Changed });
    assert!(bed.has(BEFORE));
    bed.server.fails.borrow_mut().clear();
    assert_eq!(give(&bed, Uploads::Usual), done(Uploads::Usual));
    assert_eq!((stalwart.limits.borrow().clone(), bed.has(BEFORE)), (usual(), false));
}

#[test]
fn a_file_that_says_no_limits_is_not_used() {
    let (bed, stalwart) = bed("uploads-file", raised());
    bed.owned.bed.home.place().make_folder(Path::new("/etc/azlin"), 0o755).unwrap();
    bed.owned.bed.put(BEFORE, "maxUploadCount=1");
    assert_eq!(give(&bed, Uploads::Usual), Ended::No(RootNo::Mail(No::NotWritten)));
    assert_eq!((stalwart.limits.borrow().clone(), bed.has(BEFORE)), (raised(), true));
}
