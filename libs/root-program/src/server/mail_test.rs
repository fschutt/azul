use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    rc::Rc,
};

use azlin_orders::{
    server::kernel,
    testing::HOSTILE,
    Ended, Unsure,
};

use super::*;
use crate::{server::bed::Bed, No as RootNo, Order as RootOrder};

const MAIL: u32 = 998;
const ANNA: &str = "/etc/azlin/mailboxes/anna@example.org.secret";
const ENV: &str = "STALWART_URL=http://127.0.0.1:8080\nSTALWART_USER=admin\nSTALWART_PASSWORD=0123456789abcdef0123456789abcdef\n";
/// The password in it.
pub(super) const PASSWORD: &str = "0123456789abcdef0123456789abcdef";

/// How the mail server takes a new mailbox.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    Well,
    /// It answers with this error.
    No(&'static str),
    /// The connection ends before the answer.
    Silently,
    /// It says that it made the mailbox, and that it did not.
    Both,
}

/// A mail server with two domains. `anna` is there at the second one.
struct Stalwart {
    takes: Cell<Takes>,
    /// The answer to the question about domains and accounts, when it is another one than the usual.
    looked: RefCell<Option<Posted>>,
    /// What it got: the account it was sent to, the sign-in, and the request.
    got: RefCell<Vec<(u32, String, Value)>>,
}

fn answer(json: &Value) -> Posted {
    Posted::Answer(Zeroizing::new(json.to_string().into_bytes()))
}

fn looked(domains: &Value, accounts: &Value) -> Value {
    json!({ "methodResponses": [
        ["x:Domain/get", { "list": domains }, "d"],
        ["x:Account/query", { "ids": ["a"] }, "q"],
        ["x:Account/get", { "list": accounts }, "a"],
    ] })
}

fn domains() -> Value {
    json!([{ "id": "d1", "name": "Example.org" }, { "id": "d2", "name": "second.example" }])
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, user: u32, login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        let first = request["methodCalls"][0][0].as_str().unwrap().to_string();
        self.got.borrow_mut().push((user, login.to_string(), request));
        if first == "x:Domain/get" {
            return self.looked.borrow_mut().take().unwrap_or_else(|| answer(&looked(&domains(), &json!([{ "@type": "User", "id": "a", "name": "anna", "domainId": "d2" }]))));
        }
        assert_eq!(first, "x:Account/set");
        match self.takes.get() {
            Takes::Well => answer(&json!({ "methodResponses": [["x:Account/set", { "created": { "new": { "id": "b" } }, "notCreated": null }, "s"]] })),
            Takes::No(kind) => answer(&json!({ "methodResponses": [["x:Account/set", { "notCreated": { "new": { "type": kind } } }, "s"]] })),
            Takes::Silently => Posted::NotKnown,
            Takes::Both => answer(&json!({ "methodResponses": [["x:Account/set", { "created": { "new": {} }, "notCreated": { "new": { "type": "x" } } }, "s"]] })),
        }
    }
}

/// A server with a mail server and the program that copies the mail.
fn bed(name: &str) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart { takes: Cell::new(Takes::Well), looked: RefCell::new(None), got: RefCell::default() });
    with(&bed, Box::new(stalwart.clone()));
    (bed, stalwart)
}

/// Puts a mail server on the server of the test.
pub(super) fn with(bed: &Bed, server: Box<dyn MailServer>) {
    bed.owned.work.borrow_mut().mail = server;
    bed.owned.bed.home.place().make_folder(Path::new("/etc/stalwart"), 0o750).unwrap();
    bed.owned.bed.put(ADMINISTRATOR, ENV);
    accounts(bed, true);
}

/// The files of a test belong to the one who runs it, so the program that copies the mail has that number here, and the mail server that group.
fn accounts(bed: &Bed, with_copy: bool) {
    let own = fs::metadata(bed.owned.bed.at("/etc")).unwrap();
    let mut text = format!("root:x:0:0:root:/root:/bin/bash\n{MAIL_USER}:x:{MAIL}:{}::/var/lib/stalwart:/usr/sbin/nologin\n", own.gid());
    if with_copy {
        text.push_str(&format!("{COPY_USER}:x:{}:{}::/:/usr/sbin/nologin\n", kernel::user(), own.gid()));
    }
    bed.owned.bed.put("/etc/passwd", &text);
}

fn add(bed: &Bed, address: &str, password: NewPassword) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::AddMailbox { address: Address::try_from(address.to_string()).unwrap(), password }))
}

fn typed(password: &str) -> NewPassword {
    NewPassword::Is { password: SecretText::new(password.to_string()) }
}

fn refused(no: No) -> Ended<crate::Done, RootNo> {
    Ended::No(RootNo::Mail(no))
}

#[test]
fn a_mailbox_gets_a_password_from_the_server() {
    let (bed, stalwart) = bed("mail-add");
    let Ended::Done(crate::Done::Mail(Done::Added(Password::Made { password }))) = add(&bed, "Anna@example.org", NewPassword::FromServer) else { panic!("no mailbox") };
    assert!(password.expose().len() == 48 && password.expose().bytes().all(|byte| byte.is_ascii_hexdigit()));
    // the program that copies the mail has it, and nobody else can read it
    assert_eq!(bed.owned.bed.text(ANNA), password.expose());
    let (file, folder) = (fs::metadata(bed.owned.bed.at(ANNA)).unwrap(), fs::metadata(bed.owned.bed.at(SECRETS)).unwrap());
    assert_eq!((file.permissions().mode() & 0o7777, folder.permissions().mode() & 0o7777), (0o600, 0o711));

    let got = stalwart.got.borrow();
    let [(user, login, _), (_, _, set)] = &got[..] else { panic!("{} requests", got.len()) };
    assert_eq!((*user, login.as_str()), (MAIL, "Basic YWRtaW46MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY="));
    assert_eq!(
        set["methodCalls"],
        json!([["x:Account/set", { "create": { "new": {
            "@type": "User", "name": "anna", "domainId": "d1", "credentials": { "0": { "@type": "Password", "secret": password.expose() } },
        } } }, "s"]])
    );
    // two mailboxes never get the same one
    drop(got);
    let Ended::Done(crate::Done::Mail(Done::Added(Password::Made { password: other }))) = add(&bed, "bob@example.org", NewPassword::FromServer) else { panic!("no mailbox") };
    assert_ne!(other, password);
}

#[test]
fn a_typed_password_stays_the_same_text_whatever_is_in_it() {
    for password in ["$(reboot)", "a'b\"c\\", "`id`; rm x", "\"}},\"destroy\":[\"a\"]", "  ä\u{2028}\u{1f40e} "] {
        let (bed, stalwart) = bed("mail-typed");
        assert_eq!(add(&bed, "anna@example.org", typed(password)), Ended::Done(crate::Done::Mail(Done::Added(Password::AsTyped))));
        let got = stalwart.got.borrow();
        let set = &got.last().unwrap().2["methodCalls"];
        assert_eq!(set[0][1]["create"]["new"]["credentials"]["0"]["secret"], password);
        // the request has one call, and that call makes one mailbox and does nothing else
        assert_eq!((set.as_array().unwrap().len(), set[0][1].as_object().unwrap().len()), (1, 1));
        assert_eq!(bed.owned.bed.text(ANNA), password);
        assert_eq!(bed.called("sh"), 0);
    }
    let long = "a".repeat(PASSWORD_MOST + 1);
    for password in ["", "two\nlines", "a\0", "tab\t", &long] {
        let (bed, stalwart) = bed("mail-typed-bad");
        assert_eq!(add(&bed, "anna@example.org", typed(password)), refused(No::NoPassword), "{password:?}");
        assert!(stalwart.got.borrow().is_empty() && !bed.has(ANNA));
    }
}

#[test]
fn a_mailbox_that_is_there_keeps_its_password() {
    let (bed, stalwart) = bed("mail-taken");
    let place = bed.owned.bed.home.place();
    place.make_folder(Path::new("/etc/azlin"), 0o755).unwrap();
    place.make_folder(Path::new(SECRETS), 0o711).unwrap();
    let file = format!("{SECRETS}/anna@second.example.secret");
    bed.owned.bed.put(&file, "the old one");
    assert_eq!(add(&bed, "anna@second.example", typed("hunter2")), refused(No::AddressTaken));
    assert_eq!((stalwart.got.borrow().len(), bed.owned.bed.text(&file).as_str()), (1, "the old one"));
    // the same name at the other domain is another mailbox
    assert_eq!(add(&bed, "anna@example.org", typed("hunter2")), Ended::Done(crate::Done::Mail(Done::Added(Password::AsTyped))));
    assert_eq!(bed.owned.bed.text(&file), "the old one");
    // a domain that the mail server does not have
    assert_eq!(add(&bed, "anna@third.example", typed("hunter2")), refused(No::NoDomain));
}

#[test]
fn what_the_mail_server_refuses_leaves_no_password_behind() {
    for (takes, no) in [(Takes::No("validationFailed"), No::Refused), (Takes::No("primaryKeyViolation"), No::AddressTaken), (Takes::No("forbidden"), No::Refused)] {
        let (bed, stalwart) = bed("mail-refused");
        stalwart.takes.set(takes);
        assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(no));
        assert!(!bed.has(ANNA));
    }
    // nobody knows whether the mailbox is there now, so the answer does not say that it failed
    for takes in [Takes::Silently, Takes::Both] {
        let (bed, stalwart) = bed("mail-silent");
        stalwart.takes.set(takes);
        assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), Ended::NotKnown(Unsure::NotSeen));
        assert!(bed.has(ANNA));
    }
}

#[test]
fn an_answer_that_is_not_understood_makes_no_mailbox() {
    let anna = json!([]);
    let twice = json!([{ "id": "d1", "name": "example.org" }, { "id": "d2", "name": "EXAMPLE.org" }]);
    let mut again = looked(&domains(), &anna);
    let first = again["methodResponses"][0].clone();
    again["methodResponses"].as_array_mut().unwrap().push(first);
    for (at, bad) in [
        json!({}),
        json!({ "methodResponses": [] }),
        json!({ "methodResponses": [["error", { "type": "forbidden" }, "d"], ["x:Account/get", { "list": [] }, "a"]] }),
        json!({ "methodResponses": [["x:Domain/get", { "list": domains() }, "d"], ["error", { "type": "forbidden" }, "a"]] }),
        looked(&json!([{ "id": 7, "name": "example.org" }]), &anna),
        looked(&domains(), &json!([{ "id": "a" }])),
        looked(&twice, &anna),
        again,
    ]
    .iter()
    .enumerate()
    {
        let (bed, stalwart) = bed("mail-strange");
        *stalwart.looked.borrow_mut() = Some(answer(bad));
        assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(No::Answer), "{at}");
        assert!(stalwart.got.borrow().len() == 1 && !bed.has(ANNA), "{at}");
    }
    for (posted, no) in [(Posted::NotKnown, No::Answer), (Posted::No(No::OtherProgram), No::OtherProgram), (Posted::No(No::NotLetIn), No::NotLetIn)] {
        let (bed, stalwart) = bed("mail-other");
        *stalwart.looked.borrow_mut() = Some(posted);
        assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(no));
    }
}

#[test]
fn without_its_administrator_the_mail_server_is_not_asked() {
    let (bed, stalwart) = bed("mail-administrator");
    let mut texts: Vec<String> = HOSTILE.iter().map(|hostile| format!("STALWART_USER=admin\nSTALWART_PASSWORD={hostile}x y\n")).collect();
    texts.extend(["", "STALWART_USER=admin\n", "STALWART_USER=\nSTALWART_PASSWORD=a\n", "STALWART_USER=a:b\nSTALWART_PASSWORD=c\n"].map(String::from));
    // two passwords: a shell takes the last one, and another program the first
    texts.push(format!("{ENV}STALWART_PASSWORD=another\n"));
    for text in texts {
        bed.owned.bed.put(ADMINISTRATOR, &text);
        assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(No::Administrator), "{text:?}");
    }
    bed.owned.bed.home.place().remove(Path::new(ADMINISTRATOR)).unwrap();
    assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(No::NotThere));
    // the program is there without its account
    bed.owned.bed.put(ADMINISTRATOR, ENV);
    bed.owned.bed.put("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\n");
    assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(No::NotThere));
    assert!(stalwart.got.borrow().is_empty());
}

#[test]
fn the_password_for_the_copy_is_written_before_the_mailbox_is_made() {
    // the folder is not only root's: another account could put its own file there
    let (bed, stalwart) = bed("mail-folder");
    let place = bed.owned.bed.home.place();
    place.make_folder(Path::new("/etc/azlin"), 0o755).unwrap();
    place.make_folder(Path::new(SECRETS), 0o777).unwrap();
    assert_eq!(add(&bed, "anna@example.org", NewPassword::FromServer), refused(No::NotStored));
    assert_eq!(stalwart.got.borrow().len(), 1, "only the question");

    // a server without the program that copies the mail gets no file
    let (bed, stalwart) = self::bed("mail-no-copy");
    accounts(&bed, false);
    assert_eq!(add(&bed, "anna@example.org", typed("hunter2")), Ended::Done(crate::Done::Mail(Done::Added(Password::AsTyped))));
    assert!(stalwart.got.borrow().len() == 2 && !bed.has(SECRETS));
}

#[test]
fn no_password_is_in_the_record_of_the_orders() {
    let (bed, _) = bed("mail-record");
    let Ended::Done(crate::Done::Mail(Done::Added(Password::Made { password }))) = add(&bed, "anna@example.org", NewPassword::FromServer) else { panic!("no mailbox") };
    assert_eq!(add(&bed, "bob@example.org", typed("hunter2-typed")), Ended::Done(crate::Done::Mail(Done::Added(Password::AsTyped))));
    let mut folders = vec![bed.owned.bed.at("/")];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let about = fs::symlink_metadata(&path).unwrap();
            if about.is_dir() {
                folders.push(path);
            } else if about.is_file() && !path.starts_with(bed.owned.bed.at(SECRETS)) {
                let bytes = fs::read(&path).unwrap();
                let has = |text: &str| bytes.windows(text.len()).any(|found| found == text.as_bytes());
                assert!(!has(password.expose()) && !has("hunter2-typed"), "{}", path.display());
                seen += 1;
            }
        }
    }
    assert!(seen > 3, "{seen} files");
}
