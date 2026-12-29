use std::sync::Mutex;

use azul_storage::{testing::TempDir, HttpReply, LocalDrive};

use super::*;

/// A network with one answer for every address; it counts.
struct Web {
    status: u16,
    body: Vec<u8>,
    asked: Mutex<Vec<String>>,
}

impl Web {
    fn new(status: u16, body: &[u8]) -> Web {
        Web { status, body: body.to_vec(), asked: Mutex::default() }
    }
}

impl Transport for Web {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        Ok(HttpReply { status: self.status, headers: Vec::new(), body: self.body.clone() })
    }
}

fn starter(id: &str) -> &'static Starter {
    STARTERS.iter().find(|starter| starter.id() == id).unwrap()
}

fn order(id: &str, key: &str) -> Order {
    Order { starter: starter(id), key: key.to_string(), language: "en_US" }
}

fn dialog() -> Dialog {
    Dialog { drive_id: "home".to_string(), folder: String::new(), place: "Home".to_string(), fixed: None, query: String::new(), hot: 0, name: "Website".to_string(), stage: Stage::Choosing, error: Text::default() }
}

#[test]
fn every_row_without_a_download_makes_its_folder_and_asks_nobody() {
    let dir = TempDir::new("azdrive-website");
    let drive = LocalDrive::new(dir.path().to_path_buf());
    let web = Web::new(500, b"");
    for one in STARTERS.iter().filter(|starter| starter.with != MadeWith::WordPress) {
        let key = format!("sites/My {}/", one.id());
        assert_eq!(make(&drive, &web, order(one.id(), &key)).end, Ok(()), "{}", one.name);
        let folder = dir.path().join(&key);
        let text = std::fs::read_to_string(folder.join("azproxy.json")).unwrap();
        assert!(text.contains(&format!("\"name\": \"My {}\"", one.id())), "{}", one.name);
        for (path, text) in one.render(&format!("My {}", one.id()), "en_US") {
            assert_eq!(std::fs::read_to_string(folder.join(&path)).unwrap(), text, "{} {path}", one.name);
        }
    }
    assert!(web.asked.lock().unwrap().is_empty());
}

/// Every template of the menu stands in the list, in the list's order, and a window for it asks for the name alone.
#[test]
fn the_templates_of_the_menu_are_rows_of_the_list() {
    let places: Vec<usize> = MOST_USED.iter().map(|with| STARTERS.iter().position(|starter| starter.with == *with).unwrap()).collect();
    assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "{places:?}");
    let astro = starter("astro");
    let mut dialog = dialog();
    dialog.fixed = starter_of(astro.with);
    assert_eq!(dialog.chosen().map(Starter::id), Some("astro"));
    assert_eq!(dialog.scene(), None);
}

#[test]
fn a_folder_with_something_in_it_is_left_alone() {
    let dir = TempDir::new("azdrive-website");
    let drive = LocalDrive::new(dir.path().to_path_buf());
    drive.put("shop/index.html", b"mine").unwrap();
    let made = make(&drive, &Web::new(200, b""), order("static", "shop/"));
    assert_eq!(made.end, Err(Problem::Taken("shop".to_string())));
    assert_eq!(drive.get("shop/index.html").unwrap(), b"mine");
    assert!(!dir.path().join("shop/azproxy.json").exists());
    // an empty folder is free
    drive.create_folder("empty/").unwrap();
    assert_eq!(make(&drive, &Web::new(200, b""), order("static", "empty/")).end, Ok(()));
}

#[test]
fn a_wordpress_is_not_begun_without_the_files_of_its_makers() {
    let dir = TempDir::new("azdrive-website");
    let drive = LocalDrive::new(dir.path().to_path_buf());
    let host = "downloads.wordpress.org".to_string();
    let web = Web::new(200, b"another file");
    assert_eq!(make(&drive, &web, order("wordpress", "blog/")).end, Err(Problem::OtherFile(host.clone())));
    assert_eq!(web.asked.lock().unwrap().as_slice(), ["https://downloads.wordpress.org/release/wordpress-7.2.zip"]);
    assert_eq!(make(&drive, &Web::new(503, b""), order("wordpress", "blog/")).end, Err(Problem::NoAnswer(host)));
    assert!(!dir.path().join("blog").exists());
}

#[test]
fn a_file_of_the_template_wins_over_one_of_a_download() {
    let dir = TempDir::new("azdrive-website");
    let drive = LocalDrive::new(dir.path().to_path_buf());
    let mut folder = Folder { drive: &drive, key: "blog/", made: HashSet::new(), written: HashSet::new() };
    folder.put("app/wp-config.php", b"ours").unwrap();
    folder.put("app/wp-config.php", b"theirs").unwrap();
    folder.put("app/wp-includes/version.php", b"7").unwrap();
    assert_eq!((drive.get("blog/app/wp-config.php").unwrap(), drive.get("blog/app/wp-includes/version.php").unwrap()), (b"ours".to_vec(), b"7".to_vec()));
}

#[test]
fn the_list_is_the_one_of_the_shared_table() {
    let _words = crate::l10n::in_english();
    let ids = |dialog: &Dialog| dialog.shown().iter().map(|starter| starter.id()).collect::<Vec<_>>();
    let mut dialog = dialog();
    assert_eq!(ids(&dialog), STARTERS.iter().map(Starter::id).collect::<Vec<_>>());
    assert_eq!(dialog.chosen().map(Starter::id), Some("static"));
    dialog.search("press".to_string());
    assert_eq!(ids(&dialog), ["vitepress", "wordpress"]);
}

/// Somebody who chose a row and then types on keeps it as long as it fits.
#[test]
fn the_chosen_row_stays_while_it_fits_the_search() {
    let _words = crate::l10n::in_english();
    let mut dialog = dialog();
    dialog.search("press".to_string());
    dialog.hot = 1;
    dialog.search("wordpress".to_string());
    assert_eq!((dialog.hot, dialog.chosen().map(Starter::id)), (0, Some("wordpress")));
    dialog.search(String::new());
    assert_eq!(dialog.chosen().map(Starter::id), Some("wordpress"));
    dialog.search("astro".to_string());
    assert_eq!(dialog.chosen().map(Starter::id), Some("astro"));
    dialog.search("no such thing".to_string());
    assert!(dialog.chosen().is_none());
}
