use std::sync::Mutex;

use azul_storage::testing::TempDir;

use super::{
    super::{
        ask::Class,
        bed::{app_version, html, told, Told},
        rules::{Again, Rules},
        Id,
    },
    *,
};
use crate::fixtures::HOST;

struct Bed {
    app: Arc<Told>,
    folder: PathBuf,
}

impl Around for Bed {
    fn app(&self, _host: &str, _shared: &Arc<Shared>) -> Option<Arc<dyn App>> {
        Some(Arc::clone(&self.app) as Arc<dyn App>)
    }

    fn folder(&self, _host: &str) -> Option<PathBuf> {
        Some(self.folder.clone())
    }

    fn door(&self, _host: &str) -> (bool, u16) {
        (true, 443)
    }
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("{what} did not happen");
}

/// The whole way of the pages of a site: made when the app is ready, given from memory, made again when their time is up, and back after a
/// restart.
#[test]
fn the_pages_of_a_site_are_kept_up_to_date_without_a_visitor() {
    let dir = TempDir::new("kept");
    let site = app_version(&dir, 1);
    let gate = Arc::new(Mutex::new(()));
    let behind = Arc::clone(&gate);
    let app = Arc::new(told(move |request, count| {
        drop(behind.lock().unwrap());
        if request.target == "/" { html(&format!("<link rel=stylesheet href='/static/a.css'>front {count}")) } else { b"HTTP/1.1 404 Not Found\r\n\r\n".to_vec() }
    }));
    let now = Arc::new(std::sync::atomic::AtomicU64::new(1_800_000_000));
    let clock: Clock = {
        let now = Arc::clone(&now);
        Arc::new(move || now.load(Ordering::SeqCst))
    };
    let bed = Arc::new(Bed { app: Arc::clone(&app), folder: dir.path().join("site") });
    std::fs::create_dir_all(bed.folder.join("state")).unwrap();
    let start = || {
        let shared = Arc::new(Shared::new(None));
        shared.set_arc(Arc::clone(&site));
        shared.kept.set_rules(&site.root, Rules::rows(&[], Again::Every(100), &["/"], 0));
        let sites = Arc::new(Sites::new());
        sites.add(HOST, Arc::clone(&shared));
        (Renderer::new(sites, Arc::clone(&bed) as Arc<dyn Around>, Arc::clone(&clock)), shared)
    };
    let (mut renderer, shared) = start();
    renderer.look();
    assert_eq!(app.count(), 0, "the app is not ready yet");
    shared.kept.app_is(&site.root, true);
    assert_eq!(renderer.look(), 1);
    let front = Id { root: site.root, text: Arc::from("/"), door: Door { secure: true, port: 0 } };
    let page = |shared: &Shared| shared.kept.before(&front, Class { door: front.door, ..Class::default() }).map(|copy| String::from_utf8(copy.parts.plain.to_vec()).unwrap().split("front ").nth(1).unwrap().to_string());
    wait("the first render", || page(&shared).is_some() && renderer.is_on() == 0);
    renderer.look();
    assert!(shared.kept.view().files.contains_key("/static/a.css"), "the style of the page is in memory");
    let report = std::fs::read_to_string(bed.folder.join("state").join("pages.json")).unwrap();
    assert!(report.contains("\"kept\":1"), "{report}");
    let notes = shared.kept.take_notes();
    assert!(notes.iter().any(|note| note.starts_with("pages: version 1: 1 of 1 made")), "{notes:?}");

    now.fetch_add(101, Ordering::SeqCst);
    assert_eq!(page(&shared).as_deref(), Some("1"));
    assert_eq!(renderer.look(), 1);
    wait("the second render", || page(&shared).as_deref() == Some("2") && renderer.is_on() == 0);
    renderer.look();

    // What the app wrote meanwhile is not known, so a page from the disk is made again at the first look. Until the app has answered it is given.
    let waits = gate.lock().unwrap();
    let (mut renderer, shared) = start();
    renderer.look();
    assert_eq!(page(&shared).as_deref(), Some("2"), "back from the disk before the app has answered");
    drop(waits);
    wait("the render after the start", || page(&shared).as_deref() == Some("3") && renderer.is_on() == 0);
}
