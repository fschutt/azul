use std::sync::Mutex;

use azul_storage::testing::TempDir;

use super::{
    super::{
        ask::languages_of,
        bed::{app_version, ask, at, html, id, kept, rules, told, Told},
        copy::Varies,
        render::{page, Answer},
        End,
    },
    *,
};
use crate::{
    peers::changes::{Change, Changes, Of, What},
    site::Site,
};

const T: u64 = 1_800_000_000;
const SITE: &str = "a.de";

/// Two servers: `here` asks and `there` answers, each with a memory, an app and what it knows of changes.
struct Bed {
    site: Arc<Site>,
    here: Kept,
    app: Told,
    far: Far,
}

struct Far {
    there: Kept,
    app: Told,
    here_knows: Mutex<Changes>,
    there_knows: Mutex<Changes>,
    /// What becomes of the page on its way.
    way: fn(Vec<u8>) -> Vec<u8>,
    said: Mutex<Vec<Said>>,
}

impl Network for Far {
    fn ask(&self, wanted: &Wanted<'_>) -> Asked {
        let question = Question { root: wanted.id.root, class: wanted.class, how: wanted.how, text: wanted.id.text.to_string() };
        let said = answer(&self.there, &self.app, &question, &|| self.there_knows.lock().unwrap().seen(), at(T));
        self.said.lock().unwrap().push(match &said {
            Said::HasIt(_) => Said::HasIt(Vec::new()),
            said => said.clone(),
        });
        match said {
            Said::HasIt(bytes) => Asked::Said(Said::HasIt((self.way)(bytes))),
            said => Asked::Said(said),
        }
    }

    fn judge(&self, text: &str, seen: &Seen) -> Holds {
        self.here_knows.lock().unwrap().judge(seen, SITE, Of::Page(text))
    }
}

struct Here<'a>(&'a Bed);

impl App for Here<'_> {
    fn is_page(&self, site: &Arc<Site>, text: &str) -> bool {
        self.0.app.is_page(site, text)
    }

    fn ask(&self, site: &Arc<Site>, request: &azrun::http::Request, secure: bool, most: usize) -> Answer {
        self.0.app.ask(site, request, secure, most)
    }

    fn network(&self) -> Option<&dyn Network> {
        Some(&self.0.far)
    }
}

fn bed(dir: &TempDir, there: impl Fn(&azrun::http::Request, usize) -> Vec<u8> + Send + Sync + 'static) -> Bed {
    let site = app_version(dir, 1);
    let far = Far { there: kept(&site, rules(Again::Every(100))), app: told(there), here_knows: Mutex::new(Changes::new("here", 1)), there_knows: Mutex::new(Changes::new("there", 2)), way: |bytes| bytes, said: Mutex::default() };
    Bed { here: kept(&site, rules(Again::Every(100))), app: told(|_, _| html("made here")), site, far }
}

impl Bed {
    fn has_there(&self, text: &str) {
        page(&self.far.there, &self.far.app, &id(&self.site, text), Class::default(), Haste::Visitor, at(T));
    }

    /// What a visitor of `here` gets, or the renderer of it, as text; nothing for a page that is none for everybody.
    fn gets(&self, text: &str, class: Class, haste: Haste) -> String {
        match page(&self.here, &Here(self), &id(&self.site, text), class, haste, at(T)).end {
            End::Kept(copy) => String::from_utf8_lossy(&copy.parts.plain).into_owned(),
            _ => String::new(),
        }
    }

    fn said(&self) -> Vec<Said> {
        std::mem::take(&mut *self.far.said.lock().unwrap())
    }
}

/// Something of the site is written: `there` does it, and `here` hears of it or not.
fn writes_there(bed: &Bed, is_heard: bool) {
    let word = bed.far.there_knows.lock().unwrap().note(&[Change { site: SITE.to_string(), what: What::Shown }]).expect("a word");
    bed.far.there.heard(&crate::kept::word::What::All, 0);
    if is_heard {
        bed.far.here_knows.lock().unwrap().hear(&word);
        bed.here.heard(&crate::kept::word::What::All, 0);
    }
}

#[test]
fn a_page_that_another_server_has_is_not_made_here() {
    let dir = TempDir::new("near");
    let bed = bed(&dir, |request, _| format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nVary: User-Agent\r\nX-A: b\r\n\r\n<a href='/p?id=1'>{}</a>", request.header("User-Agent").unwrap_or("").contains("Mobile")).into_bytes());
    let phone = Class { phone: true, ..Class::default() };
    bed.has_there("/");
    assert_eq!(bed.gets("/", Class::default(), Haste::Visitor), "<a href='/p?id=1'>false</a>");
    assert_eq!((bed.said(), bed.app.count()), (vec![Said::HasIt(Vec::new())], 0));
    let copy = bed.here.copy_of(&id(&bed.site, "/"), &ask("/")).expect("it is kept here now");
    assert_eq!((copy.parts.headers.clone(), copy.parts.varies, copy.made.on_write), (vec![("X-A".to_string(), "b".to_string())], Varies { phone: true, language: false }, true));
    assert!(bed.here.keeps(&bed.site.root, "/p", "id=1").is_ok(), "the links of the page are known here as if it was made here");
    // The page of a computer is none for a phone. The other server has none for phones, and makes one when nobody waits.
    assert_eq!(bed.gets("/", phone, Haste::Visitor), "made here");
    assert_eq!(bed.said(), [Said::None]);
    bed.here.purge();
    assert_eq!(bed.gets("/", phone, Haste::Nobody), "<a href='/p?id=1'>true</a>");
}

#[test]
fn a_page_that_is_older_than_a_write_never_comes() {
    let dir = TempDir::new("near");
    let bed = bed(&dir, |_, count| html(&format!("there {count}")));
    bed.has_there("/");
    // There it is known.
    writes_there(&bed, true);
    assert_eq!(bed.gets("/", Class::default(), Haste::Visitor), "made here");
    assert_eq!(bed.said(), [Said::Older]);
    // Nobody waits: the other server makes it, once for everybody who asks.
    bed.here.purge();
    assert_eq!(bed.gets("/", Class::default(), Haste::Nobody), "there 2");
    bed.here.purge();
    assert_eq!((bed.gets("/", Class::default(), Haste::Visitor), bed.far.app.count()), ("there 2".to_string(), 2));
    // It is known here, and the word has not come there yet.
    bed.said();
    bed.here.purge();
    let word = bed.far.here_knows.lock().unwrap().note(&[Change { site: SITE.to_string(), what: What::Shown }]).expect("a word");
    assert_eq!(bed.gets("/", Class::default(), Haste::Visitor), "made here");
    assert_eq!(bed.said(), [Said::HasIt(Vec::new())], "the other server takes its page for a good one");
    // Then it has. A change of another site is none of this one, and one that was announced and has not come may be.
    bed.far.there_knows.lock().unwrap().hear(&word);
    bed.here.purge();
    bed.has_there("/b");
    bed.far.here_knows.lock().unwrap().note(&[Change { site: "b.de".to_string(), what: What::Shown }]);
    assert_eq!(bed.gets("/b", Class::default(), Haste::Visitor), "there 3");
    bed.here.purge();
    for last in [0, 1] {
        assert!(!bed.far.here_knows.lock().unwrap().hear_of(&Arc::from("third"), 3, last));
    }
    assert_eq!(bed.gets("/b", Class::default(), Haste::Visitor), "made here");
}

/// The other server's clock is 1,000 seconds ahead, or as much behind: the page is as old as it is, and right for the rest of the time that it has there.
#[test]
fn the_time_of_a_page_goes_by_the_clock_of_this_server() {
    for now in [T - 1_000, T + 1_000] {
        let dir = TempDir::new("near");
        let bed = bed(&dir, |_, _| html("there"));
        let there = id(&bed.site, "/");
        assert!(matches!(page(&bed.far.there, &bed.far.app, &there, Class::default(), Haste::Visitor, at(T - 40)).end, End::Kept(_)));
        // Up to a fifth of its time is taken off when it is made.
        let rest = bed.far.there.copy_of(&there, &ask("/")).expect("it is kept there").made.due - T;
        assert!((40..=60).contains(&rest), "{rest}");
        assert!(matches!(page(&bed.here, &Here(&bed), &there, Class::default(), Haste::Visitor, at(now)).end, End::Kept(_)));
        let made = bed.here.copy_of(&there, &ask("/")).expect("it is kept here").made;
        assert_eq!((made.at, made.due, bed.app.count()), (now - 40, now + rest, 0));
    }
}

#[test]
fn a_change_that_comes_while_the_page_is_on_its_way_makes_it_old_here() {
    let dir = TempDir::new("near");
    let bed = bed(&dir, |_, _| html("there"));
    bed.has_there("/");
    assert_eq!(bed.gets("/", Class::default(), Haste::Visitor), "there");
    let copy = bed.here.copy_of(&id(&bed.site, "/"), &ask("/")).expect("kept");
    assert!(bed.here.is_right(&copy, T));
    bed.here.heard(&crate::kept::word::What::All, 0);
    assert!(!bed.here.is_right(&copy, T));
}

#[test]
fn a_page_that_is_not_for_everybody_there_never_comes() {
    let dir = TempDir::new("near");
    let bed = bed(&dir, |request, _| match request.target.as_str() {
        "/mine" => b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: a=1\r\n\r\nmine".to_vec(),
        _ => html("there"),
    });
    bed.here.set_gate(Some(Arc::new(|path| path != "/closed")));
    assert_eq!(bed.gets("/closed", Class::default(), Haste::Nobody), "");
    assert!(bed.said().is_empty(), "nobody is asked for a page that is none here");
    for _ in 0..2 {
        assert_eq!(bed.gets("/mine", Class::default(), Haste::Nobody), "made here");
        assert_eq!(bed.said(), [Said::NotAllowed], "the other server sees that each visitor has his own");
    }
    // A folder that is closed there and not here yet.
    bed.has_there("/members");
    bed.far.there.set_gate(Some(Arc::new(|path| path != "/members")));
    assert_eq!(bed.gets("/members", Class::default(), Haste::Visitor), "made here");
    assert_eq!(bed.said(), [Said::NotAllowed]);
    // The owner paused the site there.
    bed.has_there("/a");
    bed.far.there.set_paused(true);
    assert_eq!(bed.gets("/a", Class::default(), Haste::Nobody), "made here");
    assert_eq!(bed.said(), [Said::NotAllowed]);
    // Two versions are shown here: which one a visitor gets is not said by the page.
    bed.far.there.set_paused(false);
    bed.here.set_open(false);
    assert_eq!(bed.gets("/b", Class::default(), Haste::Nobody), "made here");
    assert!(bed.said().is_empty());
}

#[test]
fn what_is_no_page_of_this_program_or_was_changed_on_its_way_is_not_taken() {
    let ways: [fn(Vec<u8>) -> Vec<u8>; 5] = [
        |_| Vec::new(),
        |mut bytes| {
            let last = bytes.len() - 40;
            bytes[last] ^= 1;
            bytes
        },
        |mut bytes| {
            bytes.pop();
            bytes
        },
        // Without what its server knew.
        |bytes| bytes[bytes.iter().position(|byte| *byte == b'\n').unwrap()..].to_vec(),
        |bytes| {
            // A whole page, for one visitor.
            let page = Page::unpack(&bytes).unwrap();
            let mut parts = page.read.parts;
            parts.headers.push(("Set-Cookie".to_string(), "a=1".to_string()));
            Page::pack(page.now, &page.seen, &page.read.text, &parts.copy(page.read.class, Kind::Page, page.read.made))
        },
    ];
    for (at, way) in ways.into_iter().enumerate() {
        let dir = TempDir::new("near");
        let mut bed = bed(&dir, |_, _| html("there"));
        bed.far.way = way;
        bed.has_there("/");
        assert_eq!(bed.gets("/", Class::default(), Haste::Visitor), "made here", "{at}");
        assert_eq!(bed.said(), [Said::HasIt(Vec::new())]);
    }
}

#[test]
fn a_question_that_is_no_request_of_a_visitor_gets_nothing() {
    let dir = TempDir::new("near");
    let bed = bed(&dir, |_, _| html("there"));
    bed.has_there("/");
    let ask = |text: &str, class: Class, root: [u8; 32]| answer(&bed.far.there, &bed.far.app, &Question { root, class, how: How::Make, text: text.to_string() }, &Seen::default, at(T));
    let (root, plain) = (bed.site.root, Class::default());
    assert!(matches!(ask("/", plain, root), Said::HasIt(_)));
    assert!(matches!(ask("/", Class { language: languages_of("de"), ..plain }, root), Said::HasIt(_)));
    for text in ["", "x", "//x", "/a b", "/ HTTP/1.1\r\nCookie: x=1\r\nX: ", "/a#b", "/?b=1&a=2", "/_azl/x", "/%5fazl/x"] {
        assert_eq!(ask(text, plain, root), Said::NotAllowed, "{text:?}");
    }
    assert_eq!(ask("/", Class { door: super::super::ask::Door { secure: false, port: 81 }, ..plain }, root), Said::NotAllowed);
    assert_eq!(ask("/", plain, [1; 32]), Said::None, "another version");
    assert_eq!(bed.far.app.count(), 1);
}
