use std::cell::{Cell, RefCell};

use azlin_update_flow::flow::Why;

use super::*;
use azul_storage::testing::TempDir;

const HOST: &str = "shop.example.org";

/// The servers of a site in memory: they hold versions of the folder, and the page of the site says which version of the forms and of the app it is.
struct Memory {
    folder: PathBuf,
    versions: Vec<String>,
    live: usize,
    /// The words of the calls, without the pages.
    calls: Vec<String>,
    /// The power goes at this call.
    cut_at: Option<usize>,
    count: Rc,
    /// The page breaks on the live site only.
    breaks_live: bool,
}

type Rc = std::rc::Rc<Cell<usize>>;

impl Memory {
    fn new(folder: &Path) -> Memory {
        let mut memory = Memory { folder: folder.to_path_buf(), versions: Vec::new(), live: 0, calls: Vec::new(), cut_at: None, count: Rc::default(), breaks_live: false };
        memory.versions.push(memory.read());
        memory
    }

    fn read(&self) -> String {
        let text = |path: &str| fs::read_to_string(self.folder.join(path)).unwrap_or_default();
        format!("{}|{}", text("app/wp-includes/version.php"), text("app/wp-content/plugins/forms/forms.php"))
    }

    fn step(&mut self, word: &str) {
        self.calls.push(word.to_string());
        let now = self.count.get();
        self.count.set(now + 1);
        if self.cut_at == Some(now) {
            std::panic::panic_any("cut");
        }
    }
}

impl Servers for Memory {
    fn stage(&mut self) -> Result<String, String> {
        self.step("stage");
        self.versions.push(self.read());
        Ok("word".to_string())
    }
    fn live(&mut self) -> Result<(), String> {
        self.step("live");
        self.live = self.versions.len() - 1;
        Ok(())
    }
    fn back(&mut self) -> Result<(), String> {
        self.step("back");
        self.live = self.live.saturating_sub(1);
        Ok(())
    }
    fn page(&mut self, path: &str, preview: Option<&str>) -> Result<(u16, Vec<u8>), String> {
        let version = &self.versions[if preview.is_some() { self.versions.len() - 1 } else { self.live }];
        let is_broken = version.contains("BROKEN") || (self.breaks_live && preview.is_none() && version.contains("6.0"));
        let page = format!("<a href=\"/form\">f</a><a href='https://{HOST}/shop/'>s</a><a href=\"/a.css\">c</a><a href=\"https://other.example/x\">x</a>{}", "x".repeat(1000));
        Ok(if is_broken && path == "/form" { (500, b"error".to_vec()) } else { (200, page.into_bytes()) })
    }
    fn pause(&mut self) {}
}

fn put(dir: &Path, path: &str, text: &str) {
    let file = dir.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

struct World {
    dir: TempDir,
}

impl World {
    fn new() -> World {
        let world = World { dir: TempDir::new("azproxy-site-parts") };
        put(&world.site(), "app/wp-includes/version.php", "<?php\n$wp_version = '7.1.2';\n$wp_db_version = 60717;\n");
        put(&world.site(), "app/wp-content/plugins/forms/forms.php", "<?php /*\nPlugin Name: Good Forms\nVersion: 5.9.3\n*/");
        put(&world.site(), "app/wp-content/plugins/forms/old.php", "gone in 6.0");
        put(&world.site(), "app/own.php", "mine");
        world
    }

    fn site(&self) -> PathBuf {
        self.dir.path().join("site")
    }

    fn desk(&self) -> Desk {
        Desk::new(self.dir.path(), HOST)
    }

    /// The forms in 6.0, as if they had been fetched.
    fn hands<'a>(&self, servers: &'a mut Memory, text: &str) -> SiteHands<'a> {
        let folder = "app/wp-content/plugins/forms".to_string();
        let fresh = Fresh { files: [(format!("{folder}/forms.php"), format!("<?php /*\nPlugin Name: Good Forms\nVersion: 6.0\n*/ {text}").into_bytes())].into(), replaces: vec![folder] };
        SiteHands { host: HOST.to_string(), folder: self.site(), knowledge: updates::of_folder(&self.site()).unwrap().unwrap(), fresh, copy: self.desk().copy(), servers, pages: Vec::new(), schema: Schema::Same }
    }

    fn update(&self, servers: &mut Memory, text: &str) -> Report {
        let desk = self.desk();
        let turn = lock::take(&desk.dir).unwrap();
        let task = Task { part: "site".to_string(), from: "5.9.3".to_string(), to: "6.0".to_string() };
        let report = flow::run(&turn, &task, &mut self.hands(servers, text), &mut Bench { place: &Place::new(&desk.dir), clock: &|| 1, on: &mut |_| {} }).unwrap();
        if matches!(report.end, End::Done { .. }) {
            desk.note_last(Some(&Last { from: "5.9.3".to_string(), to: "6.0".to_string(), at_ms: 1 })).unwrap();
        }
        report
    }

    fn choose(&self, choice: Choice, servers: &mut Memory) -> Option<Report> {
        choose(choice, &self.desk(), &self.site(), HOST, servers, &|| 2, &mut |_| {}).unwrap()
    }

    fn files(&self) -> BTreeMap<String, String> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                if entry.path().is_dir() {
                    walk(&entry.path(), base, out);
                } else {
                    out.insert(entry.path().strip_prefix(base).unwrap().display().to_string(), fs::read_to_string(entry.path()).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.site(), &self.site(), &mut out);
        out
    }
}

#[test]
fn a_good_version_is_seen_in_the_preview_first_and_then_by_everybody() {
    let world = World::new();
    let mut servers = Memory::new(&world.site());
    let report = world.update(&mut servers, "");
    let End::Done { tests, .. } = &report.end else { panic!("{report:?}") };
    // the two pages of the app and the two of the site that its front page links to
    assert_eq!(tests.good, 4);
    assert_eq!(servers.calls, ["stage", "live"]);
    let files = world.files();
    assert!(files["app/wp-content/plugins/forms/forms.php"].contains("6.0") && !files.contains_key("app/wp-content/plugins/forms/old.php"));
    assert_eq!(files["app/own.php"], "mine");
}

#[test]
fn a_version_that_breaks_a_page_in_the_preview_is_never_live() {
    let world = World::new();
    let (before, mut servers) = (world.files(), Memory::new(&world.site()));
    let report = world.update(&mut servers, "BROKEN");
    assert!(matches!(&report.end, End::WentBack { why: Why::NotPutIn(why), .. } if why.contains("/form")), "{report:?}");
    assert_eq!((servers.calls.as_slice(), servers.live), (["stage".to_string()].as_slice(), 0));
    assert_eq!(world.files(), before);
}

#[test]
fn a_version_that_breaks_only_when_it_is_live_goes_back_by_itself() {
    let world = World::new();
    let (before, mut servers) = (world.files(), Memory { breaks_live: true, ..Memory::new(&world.site()) });
    let report = world.update(&mut servers, "");
    assert!(matches!(&report.end, End::WentBack { why: Why::Worse(_), .. }), "{report:?}");
    assert_eq!((servers.calls.as_slice(), servers.live), (["stage", "live", "back"].map(String::from).as_slice(), 0));
    assert_eq!(world.files(), before);
}

#[test]
fn a_person_can_go_back_later_and_a_second_time_there_is_nothing() {
    let world = World::new();
    let (before, mut servers) = (world.files(), Memory::new(&world.site()));
    let _ = world.update(&mut servers, "");
    let report = world.choose(Choice::Back, &mut servers).unwrap();
    assert!(matches!(report.end, End::Done { .. }), "{report:?}");
    assert_eq!((report.from.as_str(), report.to.as_str()), ("6.0", "5.9.3"));
    assert_eq!((world.files(), servers.live), (before, 0));
    assert_eq!(world.choose(Choice::Back, &mut servers), None);
}

#[test]
fn an_update_that_was_cut_off_at_any_call_ends_with_one_whole_version() {
    for cut in 0..3 {
        let world = World::new();
        let before = world.files();
        let mut servers = Memory { cut_at: Some(cut), ..Memory::new(&world.site()) };
        let cut_off = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.update(&mut servers, ""))).is_err();
        assert_eq!(cut_off, cut < 2, "{cut}");
        if !cut_off {
            continue;
        }
        servers.cut_at = None;
        let report = world.choose(Choice::GoOn, &mut servers).unwrap();
        // the switch was on its way: the data can have changed, so the pages are looked at; without it the old version comes back
        match cut {
            0 => {
                assert!(matches!(report.end, End::WentBack { .. }), "{report:?}");
                assert_eq!((world.files(), servers.live), (before, 0));
            }
            _ => assert!(matches!(report.end, End::Done { .. }), "{report:?}"),
        }
        assert_eq!(world.choose(Choice::GoOn, &mut servers), None);
    }
}

/// A network with one directory.
struct Net(RefCell<Vec<String>>, BTreeMap<String, Vec<u8>>);

impl Transport for Net {
    fn send(&self, call: &HttpCall) -> azul_storage::Result<azul_storage::HttpReply> {
        self.0.borrow_mut().push(call.url.clone());
        let body = self.1.get(&call.url).cloned();
        Ok(azul_storage::HttpReply { status: if body.is_some() { 200 } else { 404 }, headers: Vec::new(), body: body.unwrap_or_default() })
    }
}

#[test]
fn a_look_names_each_part_with_its_newest_version_and_says_who_gave_no_answer() {
    let world = World::new();
    put(&world.site(), "app/wp-content/themes/own/style.css", "/*\nTheme Name: Our Own\nVersion: 1\n*/");
    let answer = br#"{"version":"6.0","download_link":"https://downloads.wordpress.org/plugin/forms.6.0.zip"}"#.to_vec();
    let net = Net(RefCell::default(), [("https://api.wordpress.org/plugins/info/1.2/?action=plugin_information&request%5Bslug%5D=forms".to_string(), answer)].into());
    let (_, found) = look(&net, &world.site(), HOST).unwrap();
    let said: Vec<(Kind, &str, bool)> = found.iter().map(|one| (one.part.kind, one.part.name.as_str(), one.part.newer().is_some())).collect();
    assert_eq!(said, [(Kind::Framework, "WordPress", true), (Kind::Plugin, "Good Forms", true), (Kind::Theme, "Our Own", false)]);
    assert!(matches!(&found[2].part.offer, Offer::NoAnswer(why) if why.contains("404")));
    assert!(matches!(&found[0].source, Some(Source::Known(part)) if part.sha256.is_some()));
}

#[test]
fn a_file_that_is_not_the_known_one_changes_nothing() {
    let world = World::new();
    let before = world.files();
    let net = Net(RefCell::default(), BTreeMap::new());
    let (knowledge, found) = look(&net, &world.site(), HOST).unwrap();
    let Some(Source::Known(part)) = &found[0].source else { panic!() };
    let net = Net(RefCell::default(), [(part.url.to_string(), b"another file".to_vec())].into());
    let mut servers = Memory::new(&world.site());
    let why = update(&net, &world.desk(), &world.site(), HOST, knowledge, &[&found[0]], &mut servers, &|| 1, &mut |_| {}).unwrap_err();
    assert!(why.message.contains("sha256") && why.message.contains("nothing was changed"), "{}", why.message);
    assert_eq!((world.files(), servers.calls.len()), (before, 0));
}

#[test]
fn links_are_plain_pages_of_the_same_site() {
    let page = b"<a href=\"/a/\">1</a><a href='/b?x=1'>2</a><a href=\"//evil.example/\">3</a><a href=\"/c.png\">4</a><a href=/d>5</a><a href=\"/a/\">6</a><a href=\"http://shop.example.org/e\">7</a>";
    assert_eq!(links(HOST, page), ["/a/", "/e"]);
}
