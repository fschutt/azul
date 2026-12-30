use std::{
    cell::{Cell, RefCell},
    sync::Mutex,
};

use azul_storage::{crypto::DriveKey, encrypted::MemoryIndex, meta::MemoryBucket, ops::list_all, HttpReply};

use super::*;

const PAGE: &str = "https://open.example.test/";

/// The page and the storage as a browser meets them.
struct Outside {
    page: u16,
    policy: &'static str,
    html: &'static str,
    /// What the storage answers to signed addresses, one after the other; the last one for ever.
    storage: Mutex<Vec<(u16, Option<&'static str>)>>,
    asked: Mutex<Vec<String>>,
}

impl Transport for Outside {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        if call.url == PAGE {
            let headers = vec![("Content-Security-Policy".into(), self.policy.into())];
            let reply = HttpReply { status: self.page, headers, body: self.html.into() };
            return if self.page == 0 { Err("no such host".into()) } else { Ok(reply) };
        }
        if let Some(ticket) = call.url.strip_prefix("https://token.example.test/l/") {
            let list = ticket.split_once('.').unwrap().1;
            let said = format!(r#"{{"list": "https://s3.example.test/.azlin/shares/{list}.azs?by=server", "secs": 900}}"#);
            let headers = vec![("access-control-allow-origin".into(), "*".into())];
            return Ok(HttpReply { status: 200, headers, body: said.into() });
        }
        let mut storage = self.storage.lock().unwrap();
        let (status, cors) = if storage.len() > 1 { storage.remove(0) } else { storage[0] };
        let headers = cors.map(|value| (String::from("access-control-allow-origin"), value.to_string())).into_iter().collect();
        // What a node says to a key that it does not know.
        let body = if status == 403 { "<Error><Code>InvalidAccessKeyId</Code></Error>" } else { "" };
        Ok(HttpReply { status, headers, body: body.into() })
    }
}

struct Fake {
    outside: Outside,
    keys: RefCell<Vec<String>>,
    days: Cell<u32>,
    /// The token server does not answer.
    away: Cell<bool>,
    /// The token server knows no links longer than seven days.
    old: Cell<bool>,
    waits: Cell<u32>,
}

impl Fake {
    fn new(page: u16, storage: &[(u16, Option<&'static str>)]) -> Fake {
        let policy = "default-src 'none'; connect-src 'self' https://*.example.test";
        let outside = Outside { page, policy, html: "", storage: Mutex::new(storage.to_vec()), asked: Mutex::default() };
        Fake { outside, keys: RefCell::default(), days: Cell::new(0), away: Cell::new(false), old: Cell::new(false), waits: Cell::new(0) }
    }
    fn good() -> Fake {
        Fake::new(200, &[(206, Some("*"))])
    }
}

struct By(String);

impl Presigner for By {
    fn presigned_get(&self, key: &str, secs: u64) -> Result<String, DriveError> {
        Ok(format!("https://s3.example.test/{key}?by={}&secs={secs}", self.0))
    }
}

impl World for Fake {
    fn key(&self, days: u32) -> Result<HostKey, Text> {
        self.days.set(days);
        let id = format!("AZK{}", self.keys.borrow().len());
        self.keys.borrow_mut().push(id.clone());
        Ok(HostKey { access_key_id: id, secret_access_key: Zeroizing::new("secret".into()), prefix: String::new(), expires: None })
    }
    fn end_key(&self, id: &str) -> Result<(), Text> {
        if self.away.get() {
            return Err(Text::from("the server is away"));
        }
        self.keys.borrow_mut().retain(|key| key != id);
        Ok(())
    }
    fn ticket(&self, key: &HostKey, list: &str, _ends: u64) -> Result<LinkTicket, Text> {
        if self.old.get() {
            return Err(Text::key("azdrive-weblink-err-long"));
        }
        Ok(LinkTicket::new(format!("https://token.example.test/l/{}.{list}", key.access_key_id), [7; 32]))
    }
    fn signer(&self, key: &HostKey) -> Result<Box<dyn Presigner>, Text> {
        Ok(Box::new(By(key.access_key_id.clone())))
    }
    fn outside(&self, _url: &str) -> &dyn Transport {
        &self.outside
    }
    fn wait(&self, _so_far: Duration) -> bool {
        self.waits.set(self.waits.get() + 1);
        self.waits.get() < 5
    }
}

fn drive() -> EncryptedDrive<Arc<dyn Drive>> {
    let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
    let drive = EncryptedDrive::new(bucket, DriveKey::generate().unwrap(), Arc::new(MemoryIndex::new()));
    drive.put("in/a.txt", b"a").unwrap();
    drive.put("b.txt", b"b").unwrap();
    drive
}

fn shares(drive: &EncryptedDrive<Arc<dyn Drive>>) -> usize {
    list_all(drive.inner().as_ref(), ".azlin/shares/").unwrap().len()
}

#[test]
fn a_link_has_a_key_of_its_own_and_stop_ends_both() {
    let (world, drive) = (Fake::good(), drive());
    let paths = [String::from("in/")];
    let made = make(&world, &drive, PAGE, &paths, 7 * 86_400, Some("apfel baum")).unwrap();
    assert_eq!((made.files, made.password, world.days.get()), (1, true, 7));
    let (list, _) = open_key(&made.url, Some("apfel baum")).unwrap();
    assert!(list.contains("by=AZK0"), "{list}");
    let other = make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).unwrap();
    assert_eq!((world.keys.borrow().len(), world.days.get()), (2, 1));

    stop(&world, &drive, Some(&made.id)).unwrap();
    assert_eq!(*world.keys.borrow(), ["AZK1"]);
    assert_eq!(page_links::mine(&drive).unwrap().iter().map(|link| link.id.clone()).collect::<Vec<_>>(), [other.id]);
    stop(&world, &drive, None).unwrap();
    assert!(world.keys.borrow().is_empty());
    assert_eq!(shares(&drive), 0);
}

#[test]
fn a_link_that_no_browser_opens_is_not_handed_out() {
    let cases: [(u16, &[(u16, Option<&'static str>)], &str); 6] = [
        (0, &[(206, Some("*"))], "err-page"),
        (404, &[(206, Some("*"))], "err-page"),
        (200, &[(206, None)], "err-read"),
        (200, &[(206, Some("https://other.example.test"))], "err-read"),
        (200, &[(403, None)], ""),
        (200, &[(500, None)], ""),
    ];
    let _words = crate::l10n::in_english();
    for (page, storage, why) in cases {
        let (world, drive) = (Fake::new(page, storage), drive());
        let said = make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).unwrap_err();
        let words = match why {
            "err-page" => "The page for links does not answer",
            "err-read" => "does not let a browser open links",
            _ => "",
        };
        assert!(t_text(&said).contains(words), "{page} {storage:?}: {}", t_text(&said));
        assert!(world.keys.borrow().is_empty(), "{page} {storage:?}: its key is ended");
        assert_eq!(shares(&drive), 0, "{page} {storage:?}: nothing is left of it");
    }
    let (world, drive) = (Fake::good(), drive());
    assert!(make(&world, &drive, "http://open.example.test/", &[String::from("b.txt")], 3_600, None).is_err());
    assert!(make(&world, &drive, PAGE, &[String::from("none.txt")], 3_600, None).is_err());
    assert!(world.keys.borrow().is_empty());
}

#[test]
fn a_storage_that_does_not_know_the_key_yet_is_asked_again() {
    let (world, drive) = (Fake::new(200, &[(403, None), (403, None), (206, Some("*"))]), drive());
    let made = make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).unwrap();
    assert_eq!((world.waits.get(), world.keys.borrow().len()), (2, 1));
    // Nothing of the key of a link goes out.
    let key = made.url.rsplit_once("&k=").unwrap().1.to_string();
    assert!(world.outside.asked.lock().unwrap().iter().all(|url| !url.contains(&key) && !url.contains('#')));
}

/// The only place that knows which key signed a link is its record: it was deleted when the token server did not
/// answer, and whoever had kept the list read on for a week.
#[test]
fn a_stop_that_does_not_reach_the_token_server_can_be_repeated() {
    let (world, drive) = (Fake::good(), drive());
    let paths = [String::from("b.txt")];
    let made = [0; 2].map(|_| make(&world, &drive, PAGE, &paths, 3_600, None).unwrap().id);
    let closing = || page_links::mine(&drive).unwrap().iter().map(|link| link.closing).collect::<Vec<_>>();
    world.away.set(true);
    assert!(stop(&world, &drive, Some(&made[0])).is_err(), "the person hears it");
    assert_eq!(page_links::count(drive.inner().as_ref()).unwrap(), 1, "nobody opens this one any more");
    assert_eq!(closing().iter().filter(|closing| **closing).count(), 1, "and it is still in the list");
    assert!(stop(&world, &drive, None).is_err());
    assert_eq!((page_links::count(drive.inner().as_ref()).unwrap(), closing()), (0, vec![true, true]));
    world.away.set(false);
    stop(&world, &drive, None).unwrap();
    assert!(world.keys.borrow().is_empty());
    assert_eq!((closing().len(), shares(&drive)), (0, 0));
}

/// Longer than the storage signs for: the token server opens the link, and Stop ends it by its key as any other.
#[test]
fn a_link_of_a_month_is_opened_by_the_token_server() {
    let (world, drive) = (Fake::good(), drive());
    let paths = [String::from("in/")];
    let made = make(&world, &drive, PAGE, &paths, 30 * 86_400, None).unwrap();
    assert!(made.served && world.days.get() == 31, "its key outlasts it: {}", world.days.get());
    assert!(made.url.contains("#l=https%3A%2F%2Ftoken.example.test%2Fl%2FAZK0."), "{}", made.url.as_str());
    let asked = world.outside.asked.lock().unwrap().join("\n");
    assert!(asked.contains("https://token.example.test/l/") && asked.contains("by=server"), "looked at as a browser would: {asked}");
    stop(&world, &drive, Some(&made.id)).unwrap();
    assert_eq!((world.keys.borrow().len(), shares(&drive)), (0, 0));

    let _words = crate::l10n::in_english();
    world.old.set(true);
    let said = make(&world, &drive, PAGE, &paths, 365 * 86_400, None).unwrap_err();
    assert!(t_text(&said).contains("links longer than 7 days yet"), "{}", t_text(&said));
    assert_eq!((world.keys.borrow().len(), shares(&drive)), (0, 0));
    assert!(!make(&world, &drive, PAGE, &paths, 7 * 86_400, None).unwrap().served, "seven days need no server");
}

/// The page may ask the hosts that its policy names: a link to another storage would open nothing.
#[test]
fn a_page_that_may_not_ask_this_storage_gets_no_link() {
    let _words = crate::l10n::in_english();
    let (mut world, drive) = (Fake::good(), drive());
    world.outside.policy = "connect-src 'self' https://*.azlin.io";
    let said = make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).unwrap_err();
    assert!(t_text(&said).contains("may not read from this storage"), "{}", t_text(&said));
    assert_eq!((world.keys.borrow().len(), shares(&drive)), (0, 0));
    // A web server that sends no header: the page has its policy in itself.
    world.outside.policy = "connect-src *";
    world.outside.html = r#"<meta http-equiv="Content-Security-Policy" content="connect-src 'self'">"#;
    assert!(make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).is_err());
}

/// Each transport refuses the hosts of the other class, in every shipped build: with the wrong one the page of Azlin
/// "did not answer", on every drive.
#[test]
fn the_page_and_the_storage_are_asked_over_a_connection_that_reaches_them() {
    use azul_storage::trust::admits;
    let own = "https://links.example.org/";
    for url in [crate::model::LINK_PAGE, "https://drive.s3.azlin.io/.azlin/shares/00.azs?X-Amz-Signature=0", own] {
        assert_eq!(admits(class_of(url), url, false), Ok(()), "{url}");
    }
    assert_ne!(class_of(crate::model::LINK_PAGE), class_of(own));
}

/// The app is killed or offline between the key and the link: the key is known, and goes when it is no use any more.
#[test]
fn a_key_that_could_not_be_taken_back_is_written_down() {
    let (world, drive) = (Fake::new(200, &[(500, None)]), drive());
    world.away.set(true);
    assert!(make(&world, &drive, PAGE, &[String::from("b.txt")], 3_600, None).is_err());
    let notes = page_links::ids(drive.inner().as_ref()).unwrap();
    assert_eq!((notes.len(), page_links::mine(&drive).unwrap().len()), (1, 0));
    assert_eq!(page_links::signer(&drive, &notes[0]).unwrap().as_deref(), Some("AZK0"));
    world.away.set(false);
    stop(&world, &drive, None).unwrap();
    assert_eq!((world.keys.borrow().len(), shares(&drive)), (0, 0));
}

/// Share on one file, Close, Share on another: the link of the first stood in the dialog of the second, and in the
/// clipboard.
#[test]
fn a_link_comes_to_the_dialog_that_asked_for_it_and_to_no_other() {
    let tmp = azul_storage::testing::TempDir::new("azdrive-links-dialog");
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let scene = crate::scene::DriveScene { sandbox, ..Default::default() };
    let mut s = scene.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    let link = |name: &str| {
        let made = crate::scene::SceneLink { path: name.into(), files: 1, ends: 9, password: false, since: String::new() };
        let View::New(form) = of_scene(Some(name), Some(&made), None).view else { panic!("the form") };
        form.made.unwrap()
    };
    let open = |s: &mut DriveState, number: u64, view: View| s.popup.open(Popup::Links(Box::new(Dialog::new(number, "home", view))));
    let form = || View::New(Form { paths: vec!["menu.pdf".into()], password: Zeroizing::new("apfel baum".into()), ..Form::default() });
    open(&mut s, 7, form());
    dialog(&mut s).unwrap().busy = true;
    assert!(made(&mut s, 6, "home", Ok(link("salaries.xlsx"))).is_none(), "nothing for the clipboard");
    let d = dialog(&mut s).unwrap();
    let View::New(now) = &d.view else { panic!("the form") };
    assert!(now.made.is_none() && now.password.as_str() == "apfel baum" && d.busy, "the second is untouched");
    assert!(made(&mut s, 7, "home", Ok(link("menu.pdf"))).is_some());
    let View::New(now) = &dialog(&mut s).unwrap().view else { panic!("the form") };
    assert_eq!(now.made.as_ref().unwrap().name(), "menu.pdf");
    // "My links" is open by now: the link is in it.
    open(&mut s, 8, View::Mine(Some(Vec::new())));
    assert!(made(&mut s, 7, "home", Ok(link("menu.pdf"))).is_none());
    assert!(matches!(&dialog(&mut s).unwrap().view, View::Mine(Some(links)) if links.len() == 1));
}

/// Every text the dialog shows, and the ids of its parts.
fn shown(dialog: &Dialog) -> (String, Vec<String>) {
    fn walk(dom: &Dom, out: &mut Vec<String>) {
        out.extend(dom.root.node_type.get_text().into_option().map(|text| text.as_str().to_string()));
        dom.children.as_slice().iter().for_each(|child| walk(child, out));
    }
    let (title, dom) = dialog_parts(dialog, &RefAny::new(()));
    let mut out = Vec::new();
    walk(&dom, &mut out);
    (title, out)
}

#[test]
fn the_dialog_says_what_can_be_done_in_every_state() {
    let _words = crate::l10n::in_english();
    let one = |path: &str, since: &str| crate::scene::SceneLink {
        path: path.into(),
        files: 3,
        ends: 1_798_000_000,
        password: since.is_empty(),
        since: since.into(),
    };
    let has = |texts: &[String], wanted: &str| assert!(texts.iter().any(|text| text.contains(wanted)), "{wanted}: {texts:?}");

    let (title, texts) = shown(&of_scene(Some("a/Photos/"), None, None));
    assert_eq!(title, "Share “Photos”");
    has(&texts, "Password (optional)");
    has(&texts, "Create link");
    let (_, texts) = shown(&of_scene(Some("a/Photos/"), Some(&one("a/Photos/", "")), None));
    has(&texts, "Link copied");
    has(&texts, "3 files · Until ");
    assert!(!texts.iter().any(|text| text == "Create link"));

    let mut mine = of_scene(None, None, Some(&[one("a/plan.txt", ""), one("b.txt", "changed"), one("c/", "gone"), one("d", "closing")]));
    let (title, texts) = shown(&mine);
    assert_eq!(title, "My links");
    has(&texts, "the link opens the old file.");
    has(&texts, "Moved or deleted");
    assert_eq!(texts.iter().filter(|text| *text == "Stop").count(), 4);
    assert_eq!(texts.iter().filter(|text| *text == "Copy link").count(), 3, "a link that is over is not copied");
    has(&texts, "Press Stop again");
    mine.asked = Some((format!("{:032x}", 1), Instant::now()));
    let (_, texts) = shown(&mine);
    assert_eq!(texts.iter().filter(|text| *text == "Stop now?").count(), 1);
    has(&shown(&of_scene(None, None, Some(&[]))).1, "No links");
}

/// S0033: another member writes a record "offer.pdf" whose link leads to a page of theirs. The person copies it and sends it to a customer.
#[test]
fn a_link_that_another_member_wrote_for_another_page_cannot_be_copied() {
    let _words = crate::l10n::in_english();
    let offer = crate::scene::SceneLink { path: "offer.pdf".into(), files: 1, ends: 1_798_000_000, password: false, since: String::new() };
    for false_page in ["https://open-azlin.example/#m=x", "https://open.azlin.io@evil.example/#m=x", "http://evil.example/#m=x", "open", ""] {
        let mut mine = of_scene(None, None, Some(&[offer.clone(), offer.clone()]));
        let View::Mine(Some(links)) = &mut mine.view else { panic!("the list") };
        let Row::Bucket(first) = &mut links[0] else { panic!("a link into a bucket") };
        first.url = Zeroizing::new(false_page.to_string());
        let (_, texts) = shown(&mine);
        assert_eq!(texts.iter().filter(|text| *text == "Copy link").count(), 1, "{false_page}: only the second is the person's");
        assert!(texts.iter().any(|text| text.contains("Leads to another page")), "{false_page}: {texts:?}");
        assert_eq!(texts.iter().filter(|text| *text == "Stop").count(), 2, "it can still be ended");
    }
}

#[test]
fn a_folder_ends_in_a_slash_and_a_link_is_called_after_its_file() {
    let link = |paths: &[&str]| MyLink {
        id: String::new(),
        url: Zeroizing::default(),
        paths: paths.iter().map(ToString::to_string).collect(),
        files: 1,
        bytes: 1,
        made: 0,
        ends: 0,
        password: false,
        served: false,
        signer: None,
        closing: false,
        since: Since::Same,
    };
    let _words = crate::l10n::in_english();
    assert_eq!(name_of(&link(&["a/b/plan.txt"])), "plan.txt");
    assert_eq!(name_of(&link(&["a/Photos/"])), "Photos");
    assert_eq!(name_of(&link(&["a/Photos/", "b", "c"])), "Photos and 2 more");
}
