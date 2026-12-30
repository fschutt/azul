use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use azlin_orders::Ended;
use zeroize::Zeroizing;

use super::*;
use crate::{
    mail::Order,
    server::{
        bed::Bed,
        mail::{mail_test, Posted},
    },
    No as RootNo, Order as RootOrder,
};

/// What goes wrong at the mail server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
    Nothing,
    /// It says yes to each change and changes nothing.
    Changes,
    /// It answers no question after the first change.
    LooksAfter,
    /// It does not list the programs that are signed in.
    Programs,
    /// It does not list its hooks.
    Hooks,
}

/// When each app password and API key was made.
const MADE: &str = "2026-12-01T10:00:00Z";

/// `(kind, id)` of a credential, `(id, client id)` of a sign-in.
type Pairs = Vec<(String, String)>;

struct Account {
    name: String,
    kind: &'static str,
    description: String,
    credentials: Pairs,
    grants: Pairs,
    rules: Value,
    scripts: Value,
    roles: Value,
    permissions: Value,
}

/// A mail server with mailboxes that differ.
struct Large {
    fails: Cell<Fails>,
    changed: Cell<usize>,
    accounts: RefCell<BTreeMap<String, Account>>,
    /// The registered programs: id and client id.
    clients: RefCell<Pairs>,
}

fn pairs(of: &[(&str, &str)]) -> Pairs {
    of.iter().map(|(one, two)| (one.to_string(), two.to_string())).collect()
}

/// The accounts are called `a0000`, `a0001` ... and are listed in this order.
fn account_id(number: usize) -> String {
    format!("a{number:04}")
}

impl Large {
    fn change(&self, number: usize, change: impl FnOnce(&mut Account)) {
        change(self.accounts.borrow_mut().get_mut(&account_id(number)).unwrap());
    }

    fn get(&self, asked: &Value, before: &[Value]) -> Value {
        let accounts = self.accounts.borrow();
        let ids: Vec<Value> = match asked.get("#ids") {
            Some(_) => before.last().unwrap()[1]["ids"].as_array().unwrap().clone(),
            None => asked["ids"].as_array().unwrap().clone(),
        };
        let list: Vec<Value> = ids
            .iter()
            .filter_map(|id| accounts.get_key_value(id.as_str().unwrap()))
            .map(|(id, account)| {
                let credentials: serde_json::Map<String, Value> = account
                    .credentials
                    .iter()
                    .enumerate()
                    .map(|(at, (kind, id))| (at.to_string(), json!({ "@type": kind, "credentialId": id, "description": format!("the {kind}"), "createdAt": MADE, "secret": "***" })))
                    .collect();
                json!({
                    "id": id, "@type": account.kind, "name": account.name, "domainId": "d1", "description": account.description, "credentials": credentials,
                    "roles": account.roles, "permissions": account.permissions,
                })
            })
            .collect();
        // the mail server does not promise an order
        json!({ "list": list.into_iter().rev().collect::<Vec<_>>() })
    }

    fn answer(&self, method: &str, asked: &Value, before: &[Value]) -> Value {
        let of_account = |list: fn(&Account) -> Value| json!({ "list": list(&self.accounts.borrow()[asked["accountId"].as_str().unwrap()]) });
        match method {
            "x:Domain/get" => json!({ "list": [{ "id": "d1", "name": "one.example", "catchAllAddress": "all@one.example" }, { "id": "d2", "name": "two.example" }] }),
            "x:Account/query" => {
                let at = |name: &str| usize::try_from(asked[name].as_u64().unwrap()).unwrap();
                json!({ "ids": self.accounts.borrow().keys().skip(at("position")).take(at("limit")).collect::<Vec<_>>() })
            }
            "x:Account/get" => self.get(asked, before),
            "x:OAuthGrant/get" => of_account(|account| account.grants.iter().map(|(id, client)| json!({ "id": id, "clientId": client, "clientName": "Mail on a phone" })).collect()),
            "x:Role/get" => json!({ "list": [{ "id": "r7", "description": "Reads all mail" }, { "id": "r8" }] }),
            "x:MailRule/get" => of_account(|account| account.rules.clone()),
            "SieveScript/get" => of_account(|account| account.scripts.clone()),
            "x:OAuthClient/get" => {
                json!({ "list": self.clients.borrow().iter().map(|(id, client)| json!({ "id": id, "clientId": client, "description": "", "contacts": { "anna@one.example": true } })).collect::<Vec<_>>() })
            }
            "x:MailingList/get" => json!({ "list": [
                { "id": "l1", "emailAddress": "team@one.example", "recipients": { "anna@one.example": true, "ben@TWO.example": true } },
                { "id": "l2", "emailAddress": "news@one.example", "recipients": { "anna@one.example": true, "eve@elsewhere.example": true } },
            ] }),
            "x:MtaHook/get" | "x:MtaMilter/get" => json!({ "list": [] }),
            "x:WebHook/get" => json!({ "list": [{ "id": "w1", "url": "https://hook.example/1" }] }),
            "x:SieveSystemScript/get" => json!({ "list": [{ "id": "s1", "name": "all mail" }] }),
            "x:MtaRoute/get" => {
                assert!(!asked["properties"].as_array().unwrap().contains(&json!("auth")), "the password of a relay stays where it is");
                json!({ "list": [
                    { "id": "o1", "@type": "Local", "name": "local", "description": "Local delivery" },
                    { "id": "o2", "@type": "Mx", "name": "mx", "description": "MX delivery" },
                    { "id": "o3", "@type": "Relay", "name": "relay-01-0", "description": "Azlin Workspace: the mail of one.example through smtp.relay.example", "host": "smtp.relay.example" },
                    { "id": "o4", "@type": "Relay", "name": "by-hand", "host": "mail.elsewhere.example" },
                    { "id": "o5", "@type": "NewKind", "name": "nobody knows it" },
                ] })
            }
            set => {
                self.changed.set(self.changed.get() + 1);
                let gone: Vec<&str> = asked["destroy"].as_array().unwrap().iter().map(|id| id.as_str().unwrap()).collect();
                assert!(!gone.is_empty() && gone.len() <= AT_ONCE);
                if self.fails.get() == Fails::Changes {
                    return json!({ "destroyed": gone });
                }
                if set == "x:OAuthClient/set" {
                    self.clients.borrow_mut().retain(|(id, _)| !gone.contains(&id.as_str()));
                    return json!({ "destroyed": gone });
                }
                let mut accounts = self.accounts.borrow_mut();
                let account = accounts.get_mut(asked["accountId"].as_str().unwrap()).unwrap();
                match set {
                    "x:AppPassword/set" => account.credentials.retain(|(kind, id)| kind != "AppPassword" || !gone.contains(&id.as_str())),
                    "x:Passkey/set" => account.credentials.retain(|(kind, id)| kind != "Passkey" || !gone.contains(&id.as_str())),
                    "x:ApiKey/set" => account.credentials.retain(|(kind, id)| kind != "ApiKey" || !gone.contains(&id.as_str())),
                    "x:OAuthGrant/set" => account.grants.retain(|(id, _)| !gone.contains(&id.as_str())),
                    other => panic!("{other} was not expected"),
                }
                json!({ "destroyed": gone })
            }
        }
    }
}

impl MailServer for Rc<Large> {
    fn post(&self, _user: u32, _login: &str, body: &[u8]) -> Posted {
        if self.fails.get() == Fails::LooksAfter && self.changed.get() > 0 {
            return Posted::No(No::NotUp);
        }
        let request: Value = serde_json::from_slice(body).unwrap();
        let calls = request["methodCalls"].as_array().unwrap();
        assert!(calls.len() <= 16, "the mail server takes no more");
        let mut answers: Vec<Value> = Vec::new();
        for call in calls {
            let method = call[0].as_str().unwrap();
            let fails = matches!((self.fails.get(), method), (Fails::Programs, "x:OAuthGrant/get") | (Fails::Hooks, "x:MtaHook/get"));
            let (name, answer) = if fails { ("error", json!({ "type": "forbidden" })) } else { (method, self.answer(method, &call[1], &answers)) };
            answers.push(json!([name, answer, call[2]]));
        }
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }
}

/// `count` mailboxes. Each has a password, the app password `1`, the API key `2` and the sign-in `g` of the registered program `web`.
fn bed(name: &str, count: usize, fails: Fails) -> (Bed, Rc<Large>) {
    let account = |number| Account {
        name: format!("P{number}"),
        kind: "User",
        description: String::new(),
        credentials: pairs(&[("Password", "0"), ("AppPassword", "1"), ("ApiKey", "2")]),
        grants: pairs(&[("g", "web")]),
        rules: json!([]),
        scripts: json!([]),
        roles: json!({ "@type": "User" }),
        permissions: json!({ "@type": "Inherit" }),
    };
    let large = Rc::new(Large {
        fails: Cell::new(fails),
        changed: Cell::new(0),
        accounts: RefCell::new((0..count).map(|number| (account_id(number), account(number))).collect()),
        clients: RefCell::new(pairs(&[("c1", "web"), ("c2", "other")])),
    });
    let bed = Bed::new(name);
    mail_test::with(&bed, Box::new(large.clone()));
    (bed, large)
}

fn id_of(text: &str) -> Id {
    text.to_string().try_into().unwrap()
}

fn own(bed: &Bed, order: Order) -> Ended<Done, RootNo> {
    match bed.owned.own(RootOrder::Mail(order)) {
        Ended::Done(crate::Done::Mail(done)) => Ended::Done(done),
        Ended::No(no) => Ended::No(no),
        other => panic!("{other:?}"),
    }
}

fn page(bed: &Bed, page: Page) -> Mailboxes {
    match own(bed, Order::ListMailboxes { page }) {
        Ended::Done(Done::Mailboxes(list)) => list,
        other => panic!("{other:?}"),
    }
}

fn first(bed: &Bed) -> Mailboxes {
    page(bed, Page::First)
}

/// The way in as the lists name it.
fn named(way: &Way) -> Named {
    let made = match way {
        Way::AppPassword { .. } | Way::ApiKey { .. } | Way::Passkey { .. } => Seen::Known(MADE.into()),
        Way::Program { .. } | Way::Registered { .. } => Seen::NotKnown,
    };
    Named { way: way.clone(), made }
}

fn end(bed: &Bed, ways: &[Way]) -> Seen<BTreeSet<Way>> {
    match own(bed, Order::EndWays { ways: ways.iter().map(named).collect() }) {
        Ended::Done(Done::EndedWays(ended)) => ended.still,
        other => panic!("{other:?}"),
    }
}

fn app_password(number: usize) -> Way {
    Way::AppPassword { mailbox: id_of(&account_id(number)), id: id_of("1") }
}

fn api_key(number: usize) -> Way {
    Way::ApiKey { mailbox: id_of(&account_id(number)), id: id_of("2") }
}

fn program_of(number: usize, id: &str) -> Way {
    Way::Program { mailbox: id_of(&account_id(number)), id: id_of(id) }
}

fn web() -> Way {
    Way::Registered { id: id_of("c1") }
}

#[test]
fn each_mailbox_is_listed_with_what_opens_it() {
    let (bed, large) = bed("mail-list", 4, Fails::Nothing);
    large.change(0, |account| account.description = "azlin-locked-00010203040506ff Paul".into());
    large.change(1, |account| {
        account.rules = json!([
            { "id": "r1", "actions": { "redirect": { "addresses": { "p1@two.example": true, "eve@elsewhere.example": true } } } },
            { "id": "r2", "isEnabled": false, "actions": { "redirect": { "addresses": { "off@elsewhere.example": true } } } },
            { "id": "r3", "actions": { "moveTo": "archive" } },
        ]);
        account.scripts = json!([{ "id": "s1", "isActive": true, "name": "mine" }, { "id": "s2", "isActive": false, "name": "old" }]);
    });
    large.change(2, |account| (account.kind, account.credentials, account.grants) = ("Group", Vec::new(), Vec::new()));
    // nobody can sign in here, and the mail goes on to somebody else all the same
    large.change(3, |account| {
        (account.credentials, account.grants) = (Vec::new(), Vec::new());
        account.rules = json!([{ "id": "r1", "actions": { "redirect": { "addresses": { "eve@elsewhere.example": true } } } }]);
    });
    let Mailboxes { list, next } = first(&bed);
    assert_eq!((list.len(), next), (4, Next::End));
    assert_eq!((&list[3].ways, &list[3].sends), (&Seen::Known(Vec::new()), &Seen::Known(vec![Sends::Rule { to: vec!["eve@elsewhere.example".into()] }])));
    let made = || Seen::Known(MADE.into());
    let ways = vec![
        Found { way: app_password(0), name: "the AppPassword".into(), made: made() },
        Found { way: api_key(0), name: "the ApiKey".into(), made: made() },
        Found { way: program_of(0, "g"), name: "Mail on a phone".into(), made: Seen::NotKnown },
    ];
    let lock = Lock::With(Mark::of("azlin-locked-00010203040506ff").unwrap());
    assert_eq!(list[0], Mailbox { address: "p0@one.example".into(), lock, ways: Seen::Known(ways), rights: Seen::Known(BTreeSet::new()), sends: Seen::Known(Vec::new()) });
    let sends = vec![Sends::Rule { to: vec!["eve@elsewhere.example".into()] }, Sends::Script { name: "mine".into() }];
    assert_eq!((&list[1].lock, &list[1].sends), (&Lock::None, &Seen::Known(sends)));
    assert_eq!(list[2].ways, Seen::Known(Vec::new()), "a group has nothing to sign in with");
}

#[test]
fn a_long_list_comes_in_pages_and_misses_nobody() {
    let (bed, large) = bed("mail-pages", 203, Fails::Nothing);
    let behind = |number: u32| Last { number, id: id_of(&account_id(number as usize)) };
    let (one, two) = (first(&bed), page(&bed, Page::Behind(behind(199))));
    assert_eq!((one.list.len(), one.next, two.list.len(), two.next), (200, Next::Behind(behind(199)), 3, Next::End));
    assert_eq!(two.list[0].address.as_str(), "p200@one.example");
    assert_eq!(page(&bed, Page::Behind(behind(202))), Mailboxes { list: Vec::new(), next: Next::End });

    // mailboxes with much in them: an answer that would be too long is cut between two of them
    for number in 0..203 {
        large.change(number, |account| account.grants = (0..300).map(|at| (format!("g{at}"), "web".to_string())).collect());
    }
    // and one has more than an answer can say
    large.change(7, |account| account.grants = (0..3000).map(|at| (format!("g{at}"), "web".to_string())).collect());
    let (mut from, mut all) = (Page::First, Vec::new());
    loop {
        let page = page(&bed, from);
        assert!(!page.list.is_empty() && length(&page) < ANSWER_MOST + 200);
        all.extend(page.list);
        match page.next {
            Next::Behind(last) => {
                assert_eq!(last.number as usize + 1, all.len());
                from = Page::Behind(last);
            }
            Next::End => break,
            Next::Moved => panic!("nothing moved"),
        }
    }
    let names: Vec<String> = all.iter().map(|mailbox| mailbox.address.as_str().to_string()).collect();
    assert_eq!(names, (0..203).map(|number| format!("p{number}@one.example")).collect::<Vec<_>>());
    for (number, mailbox) in all.iter().enumerate() {
        assert_eq!(mailbox.ways == Seen::NotKnown, number == 7, "{number}");
    }
}

/// Somebody deletes a mailbox of the first page while the second one is asked for. Without the name of the last one, `a0200` would be in neither of them.
#[test]
fn a_page_behind_accounts_that_moved_is_not_taken() {
    let (bed, large) = bed("mail-pages-moved", 203, Fails::Nothing);
    let Next::Behind(last) = first(&bed).next else { panic!("only one page") };
    let gone = large.accounts.borrow_mut().remove(&account_id(3)).unwrap();
    let moved = Mailboxes { list: Vec::new(), next: Next::Moved };
    assert_eq!(page(&bed, Page::Behind(last.clone())), moved);
    large.accounts.borrow_mut().insert(account_id(3), gone);
    assert_eq!(page(&bed, Page::Behind(last.clone())).list.len(), 3);
    // the last one itself went, and with it everything behind it
    large.accounts.borrow_mut().retain(|id, _| *id < account_id(199));
    assert_eq!(page(&bed, Page::Behind(last)), moved);
}

/// Whoever is signed in at such an account can do more than read its mail.
#[test]
fn an_account_with_more_rights_than_a_new_one_is_named() {
    let (bed, large) = bed("mail-rights", 6, Fails::Nothing);
    let set = |number: usize, roles: Value, permissions: Value| large.change(number, |account| (account.roles, account.permissions) = (roles, permissions));
    let (user, inherit) = (json!({ "@type": "User" }), json!({ "@type": "Inherit" }));
    set(0, json!({ "@type": "Admin" }), inherit.clone());
    set(1, json!({ "@type": "Custom", "roleIds": { "r7": true, "r8": true, "gone": true } }), inherit.clone());
    set(2, user.clone(), json!({ "@type": "Merge", "enabledPermissions": { "impersonate": true }, "disabledPermissions": {} }));
    // a group, which gives its members what it may do
    large.change(3, |account| (account.kind, account.credentials, account.grants, account.roles) = ("Group", Vec::new(), Vec::new(), json!({ "@type": "Default" })));
    // kinds that nobody here knows
    set(4, json!({ "@type": "Owner" }), inherit);
    set(5, user, Value::Null);
    let rights: Vec<Seen<BTreeSet<Right>>> = first(&bed).list.into_iter().map(|mailbox| mailbox.rights).collect();
    let known = |rights: &[Right]| Seen::Known(rights.iter().cloned().collect());
    let role = |name: &str| Right::Role(name.into());
    let expected = [
        known(&[Right::Admin]),
        known(&[role("Reads all mail"), role("r8"), role("gone")]),
        known(&[Right::Permission("impersonate".into())]),
        known(&[]),
        Seen::NotKnown,
        Seen::NotKnown,
    ];
    assert_eq!(rights, expected);
}

/// A finger that opens the mailbox of somebody else, whom the person who left helped with a new laptop.
#[test]
fn a_passkey_is_listed_and_ends_alone() {
    let (bed, large) = bed("mail-passkey", 2, Fails::Nothing);
    large.change(1, |account| account.credentials.extend(pairs(&[("Passkey", "3"), ("Passkey", "4")])));
    let passkey = |id: &str| Way::Passkey { mailbox: id_of(&account_id(1)), id: id_of(id) };
    let Seen::Known(ways) = first(&bed).list.remove(1).ways else { panic!("not known") };
    assert!(ways.contains(&Found { way: passkey("3"), name: "the Passkey".into(), made: Seen::Known(MADE.into()) }), "{ways:?}");
    assert_eq!(end(&bed, &[passkey("3")]), Seen::Known(BTreeSet::new()));
    let left = pairs(&[("Password", "0"), ("AppPassword", "1"), ("ApiKey", "2"), ("Passkey", "4")]);
    assert_eq!(large.accounts.borrow()[&account_id(1)].credentials, left);
    // a server that does not let its administrator do this says so by the look afterwards
    large.fails.set(Fails::Changes);
    assert_eq!(end(&bed, &[passkey("4")]), Seen::Known(BTreeSet::from([passkey("4")])));
}

#[test]
fn a_mailbox_that_was_not_read_whole_is_not_called_empty() {
    let ways = |what: &str, fails: Fails, change: fn(&mut Account)| {
        let (bed, large) = bed("mail-unread", 2, fails);
        large.change(0, change);
        let list = first(&bed).list;
        assert_eq!(list[0].ways, Seen::NotKnown, "{what}");
        list[1].ways.clone()
    };
    assert_ne!(ways("a new kind of way in", Fails::Nothing, |account| account.credentials.push(("Certificate".into(), "3".into()))), Seen::NotKnown);
    assert_ne!(ways("an id that is no plain word", Fails::Nothing, |account| account.credentials[1].1 = "../1".into()), Seen::NotKnown);
    assert_eq!(ways("no list of programs", Fails::Programs, |_| {}), Seen::NotKnown);
    let (bed, large) = bed("mail-unread-rule", 1, Fails::Nothing);
    large.change(0, |account| account.rules = json!([{ "id": "r1", "actions": { "redirect": "eve@elsewhere.example" } }]));
    assert_eq!(first(&bed).list[0].sends, Seen::NotKnown);
}

#[test]
fn the_whole_server_is_listed_by_kind() {
    let whole = |fails| {
        let (bed, _) = bed("mail-whole", 0, fails);
        match own(&bed, Order::ListServer) {
            Ended::Done(Done::WholeServer(whole)) => whole,
            other => panic!("{other:?}"),
        }
    };
    let WholeServer { administrator, registered, sends } = whole(Fails::Nothing);
    // the file of the mail server is not there, so nobody can say which password it has
    assert_eq!(administrator, Seen::NotKnown);
    let program = |id: &str, name: &str| Registered { id: id_of(id), name: name.into(), contacts: vec!["anna@one.example".into()], made: Seen::NotKnown };
    assert_eq!(registered, Seen::Known(vec![program("c1", "web"), program("c2", "other")]));
    let sender = |name: &str, to: &[&str]| Seen::Known(vec![Sender { name: name.into(), to: to.iter().map(|to| Shown::from(*to)).collect() }]);
    let all = BTreeMap::from([
        (Kind::CatchAll, sender("*@one.example", &["all@one.example"])),
        (Kind::List, sender("news@one.example", &["eve@elsewhere.example"])),
        (Kind::Hook, Seen::Known(Vec::new())),
        (Kind::Milter, Seen::Known(Vec::new())),
        (Kind::WebHook, sender("w1", &["https://hook.example/1"])),
        (Kind::Script, sender("all mail", &[])),
        (Kind::Relay, Seen::Known(vec![
            Sender { name: "Azlin Workspace: the mail of one.example through smtp.relay.example".into(), to: vec!["smtp.relay.example".into()] },
            Sender { name: "by-hand".into(), to: vec!["mail.elsewhere.example".into()] },
            Sender { name: "nobody knows it".into(), to: Vec::new() },
        ])),
        (Kind::Copy, Seen::Known(Vec::new())),
    ]);
    assert_eq!(sends, all);
    assert!(sends.keys().eq(&Kind::ALL), "a kind that no answer has looks like one that nobody looked at");
    assert_eq!(whole(Fails::Hooks).sends[&Kind::Hook], Seen::NotKnown);
}

#[test]
fn only_what_the_order_names_ends() {
    let (bed, large) = bed("mail-end", 3, Fails::Nothing);
    large.change(1, |account| account.grants = pairs(&[("g", "web"), ("h", "web")]));
    assert_eq!(end(&bed, &[app_password(0), api_key(1), program_of(1, "h")]), Seen::Known(BTreeSet::new()));
    let ways = |list: &Mailboxes, at: usize| match &list.list[at].ways {
        Seen::Known(ways) => ways.iter().map(|found| found.way.clone()).collect::<Vec<_>>(),
        Seen::NotKnown => panic!(),
    };
    let left = first(&bed);
    assert_eq!(ways(&left, 0), [api_key(0), program_of(0, "g")]);
    assert_eq!(ways(&left, 1), [app_password(1), program_of(1, "g")]);
    assert_eq!(ways(&left, 2).len(), 3);
    // what is gone already is no failure, also when its mailbox is gone
    large.accounts.borrow_mut().remove(&account_id(2));
    let changed = large.accounts.borrow().len();
    assert_eq!(end(&bed, &[app_password(0)]), Seen::Known(BTreeSet::new()));
    assert_eq!(large.accounts.borrow().len(), changed);
    assert_eq!(own(&bed, Order::EndWays { ways: BTreeSet::new() }), Ended::Done(Done::EndedWays(EndedWays { still: Seen::Known(BTreeSet::new()) })));
}

/// Anna's app password `1` ended, and Ben made one that has its number now.
#[test]
fn a_new_one_with_the_number_of_an_old_one_stays() {
    let (bed, large) = bed("mail-end-other", 1, Fails::Nothing);
    for made in [Seen::Known("2026-11-30T10:00:00Z".into()), Seen::NotKnown] {
        let old = Named { way: app_password(0), made };
        assert_eq!(own(&bed, Order::EndWays { ways: BTreeSet::from([old]) }), Ended::Done(Done::EndedWays(EndedWays { still: Seen::Known(BTreeSet::new()) })));
        let old = Named { way: web(), made: Seen::Known(MADE.into()) };
        assert_eq!(own(&bed, Order::EndWays { ways: BTreeSet::from([old]) }), Ended::Done(Done::EndedWays(EndedWays { still: Seen::Known(BTreeSet::new()) })));
    }
    assert_eq!((large.changed.get(), large.clients.borrow().len()), (0, 2));
}

#[test]
fn a_registered_program_ends_at_every_mailbox() {
    let (bed, large) = bed("mail-registered", 20, Fails::Nothing);
    large.change(4, |account| account.grants.push(("h".into(), "other".into())));
    assert_eq!(end(&bed, &[web()]), Seen::Known(BTreeSet::new()));
    assert_eq!(*large.clients.borrow(), pairs(&[("c2", "other")]));
    let left: Pairs = large.accounts.borrow().values().flat_map(|account| account.grants.clone()).collect();
    assert_eq!(left, pairs(&[("h", "other")]));
}

#[test]
fn what_did_not_end_is_named() {
    let (bed, large) = bed("mail-end-not", 2, Fails::Changes);
    let ways = [app_password(0), api_key(0), program_of(1, "g")];
    assert_eq!(end(&bed, &ways), Seen::Known(BTreeSet::from(ways)));
    // the program stays registered while it is signed in somewhere: without it nobody could tell which sign-ins are its own
    assert_eq!(end(&bed, &[web()]), Seen::Known(BTreeSet::from([program_of(0, "g"), program_of(1, "g"), web()])));
    assert_eq!(large.clients.borrow().len(), 2);

    let (bed, _) = self::bed("mail-end-unseen", 1, Fails::LooksAfter);
    assert_eq!(end(&bed, &[app_password(0)]), Seen::NotKnown);
}
