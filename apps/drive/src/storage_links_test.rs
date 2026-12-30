use std::{cell::RefCell, sync::Arc};

use azcloud_kit::devices::links_memory::{LinksInMemory, MADE};
use azlin_linkkit::testing::{elsewhere, manifest, shared};
use azlin_seams::OsEntropy;
use azlin_wire::values::List;
use azul_appkit::l10n::t_text;

use super::*;

const WEEK: u64 = 7 * 86_400;
const NOW: u64 = 1_800_000_000;

/// The drive of Anna: each path is a file with a few bytes. It notes what was asked for.
#[derive(Default)]
struct Drive(RefCell<Vec<String>>);

impl Files for Drive {
    fn behind(&self, paths: &[String]) -> Result<Vec<SharedFile>, Text> {
        self.0.borrow_mut().extend(paths.iter().cloned());
        let names: Vec<(&str, &[u8])> = paths.iter().map(|path| (path.trim_end_matches('/'), b"12 EUR".as_slice())).collect();
        Ok(shared(&names, &mut OsEntropy).0.files)
    }
}

struct Anna {
    memory: Arc<LinksInMemory>,
    page: Page,
}

impl Anna {
    fn new() -> Anna {
        let page = Page { address: String::from("https://open.example.org/"), storage: elsewhere() };
        Anna { memory: Arc::default(), page }
    }

    fn does(&self, wanted: Wanted) -> Done {
        run(&self.memory.links(), &self.page, &Drive::default(), wanted, NOW)
    }

    fn shares(&self, path: &str, password: Option<&str>) -> Shown {
        let title = path.trim_end_matches('/').to_string();
        let password = password.map(|password| Zeroizing::new(password.to_string()));
        let new = New { paths: vec![path.to_string()], title, lasts: WEEK, password };
        match self.does(Wanted::Make(new)) {
            Done::Made(made) => made.unwrap(),
            Done::Listed { .. } => panic!("a link was to be made"),
        }
    }

    /// Does it, and answers the links that are there then, and the keys of the sentence above them.
    fn list(&self, wanted: Wanted) -> (Vec<Shown>, Vec<String>) {
        let Done::Listed { links, failed } = self.does(wanted) else { panic!("this answers with a list") };
        let failed = failed.iter().flat_map(Text::keys).map(ToString::to_string).collect();
        (links.unwrap(), failed)
    }
}

fn keys(why: &LinkFault) -> Vec<String> {
    says(why).keys().into_iter().map(ToString::to_string).collect()
}

#[test]
fn a_link_that_was_made_can_be_copied_and_stands_in_my_links() {
    let anna = Anna::new();
    let made = anna.shares("Offer/", Some("apple tree"));
    let address = made.address.clone().unwrap();
    let link = LinkUrl::parse(&address).unwrap();
    assert_eq!((link.base(), link.id()), ("https://open.example.org", Some(made.id)));
    assert_eq!(link.storage(), Some(&elsewhere()), "AzDrive of the visitor finds the way");
    assert_eq!((made.name(), made.ends, made.password), (String::from("Offer"), Some(NOW + WEEK), true));

    let (links, failed) = anna.list(Wanted::List);
    assert_eq!((links, failed), (vec![made], vec![]));
    assert!(!format!("{:?}", anna.list(Wanted::List)).contains(address.as_str()), "no log has the key");
}

/// The page draws a file, a folder and a choice of several each in its way.
#[test]
fn the_kind_of_a_link_follows_what_was_chosen() {
    for (paths, kind, subfolders) in [
        (&["plan.txt"][..], LinkKind::File, Switch::Off),
        (&["Offer/"][..], LinkKind::FolderSnapshot, Switch::On),
        (&["plan.txt", "Offer/"][..], LinkKind::Selection, Switch::Off),
    ] {
        let anna = Anna::new();
        let paths: Vec<String> = paths.iter().map(ToString::to_string).collect();
        let drive = Drive::default();
        let new = New { paths: paths.clone(), title: "ä".repeat(TITLE_MOST), lasts: WEEK, password: None };
        let made = run(&anna.memory.links(), &anna.page, &drive, Wanted::Make(new), NOW);
        assert!(matches!(made, Done::Made(Ok(_))));
        assert_eq!(*drive.0.borrow(), paths);
        anna.memory.rows(|rows| {
            let row = rows.values().next().unwrap();
            assert_eq!((row.kind, row.options.subfolders), (kind, subfolders));
        });
        let (links, _) = anna.list(Wanted::List);
        assert_eq!(links[0].title.as_deref(), Some("ä".repeat(TITLE_MOST / 2).as_str()), "a long name is cut");
    }
}

#[test]
fn a_link_is_stopped_alone_or_with_all_others() {
    let anna = Anna::new();
    let [first, _, _] = ["a", "b", "c"].map(|name| anna.shares(name, None));
    let (links, failed) = anna.list(Wanted::Stop(Some(first.id)));
    assert_eq!((links.len(), failed), (2, vec![]));
    assert!(links.iter().all(|link| link.id != first.id));
    let (links, failed) = anna.list(Wanted::Stop(None));
    assert_eq!((links, failed), (vec![], vec![]));
    // There is none any more, and that is no error.
    assert_eq!(anna.list(Wanted::Stop(None)), (vec![], vec![]));
}

#[test]
fn the_list_says_what_is_the_matter_with_a_link() {
    let paused = |by: &[PausedBy]| LinkState::Paused { by: List::new(by.to_vec()).unwrap() };
    for (state, note, may_resume) in [
        (LinkState::Open, None, false),
        (paused(&[PausedBy::Owner]), Some("azdrive-weblink-paused"), true),
        (paused(&[PausedBy::Lock]), Some("azdrive-weblink-paused"), true),
        (paused(&[PausedBy::Owner, PausedBy::Reports]), Some("azdrive-weblink-reported"), false),
        (paused(&[PausedBy::Operator]), Some("azdrive-weblink-paused-operator"), false),
    ] {
        let anna = Anna::new();
        let link = anna.shares("a", None).id;
        anna.memory.rows(|rows| rows.get_mut(&link).unwrap().state = state);
        let (links, _) = anna.list(Wanted::List);
        assert_eq!((links[0].note, links[0].may_resume), (note, may_resume));
        assert!(links[0].address.is_some());
    }

    let anna = Anna::new();
    let paused_link = anna.shares("a", None).id;
    let ended = anna.shares("b", None).id;
    let of_bob = anna.shares("c", None).id;
    anna.memory.rows(|rows| {
        rows.get_mut(&paused_link).unwrap().state = paused(&[PausedBy::Owner]);
        rows.get_mut(&ended).unwrap().state = LinkState::Ended { time: MADE };
        // The servers show it to Anna, who only reads there, and give her no key for it.
        rows.get_mut(&of_bob).unwrap().own = Setting::Unset;
    });
    let (links, failed) = anna.list(Wanted::Resume(paused_link));
    assert_eq!((links.len(), failed), (2, vec![]), "the ended one is gone");
    let shown = |id| links.iter().find(|link| link.id == id).unwrap();
    assert_eq!(shown(paused_link).note, None);
    let bobs = shown(of_bob);
    assert_eq!((bobs.address.is_none(), bobs.may_stop, bobs.note), (true, false, None));

    // "Stop all" leaves the link of Bob alone.
    let (links, _) = anna.list(Wanted::Stop(None));
    assert_eq!(links.iter().map(|link| link.id).collect::<Vec<_>>(), [of_bob]);
}

/// Carl could copy the links of the drive and was taken out.
#[test]
fn the_links_get_new_addresses_and_those_with_a_password_are_named() {
    let anna = Anna::new();
    let before = [anna.shares("a", None), anna.shares("b", Some("apple tree"))];
    anna.memory.waits_for_a_key(true);
    let (links, failed) = anna.list(Wanted::Renew);
    assert_eq!((links.len(), failed), (2, vec![String::from("azdrive-weblink-err-key-due")]));

    anna.memory.waits_for_a_key(false);
    let Done::Listed { links, failed } = anna.does(Wanted::Renew) else { panic!("this answers with a list") };
    let links = links.unwrap();
    let old: Vec<&str> = links.iter().filter(|link| before.contains(link)).filter_map(|link| link.title.as_deref()).collect();
    assert_eq!((links.len(), old), (2, vec!["b"]));
    let failed = failed.unwrap();
    let names = failed.phrase("azdrive-weblink-err-old-address").and_then(|phrase| phrase.get("names"));
    assert_eq!(names, Some(&Arg::from("b")));
}

/// Every key has its words, in both languages.
#[test]
fn whatever_goes_wrong_the_person_reads_why() {
    let missing = LinkFault::NotSealed(NoLink::List(NotMade::Empty));
    assert_eq!(keys(&missing), ["azdrive-weblink-err-empty"]);
    assert_eq!(keys(&LinkFault::NotAllowed(Vec::new())), ["azdrive-weblink-err-rules"]);
    assert_eq!(keys(&LinkFault::NameTaken), ["azdrive-weblink-err-other"]);

    let source = include_str!("storage_links.rs");
    let said: Vec<&str> = source.split('"').filter(|text| text.starts_with("azdrive-weblink-")).collect();
    assert!(said.len() > 15, "{said:?}");
    for key in said {
        for words in [crate::l10n::EN, crate::l10n::DE] {
            assert!(words.contains(&format!("\n{key} =")), "{key}");
        }
    }

    // The storage has lost the list of the files. Then there is no new address, and the old one stays.
    let anna = Anna::new();
    let link = anna.shares("a", None);
    anna.memory.rows(|rows| rows.get_mut(&link.id).unwrap().manifest = manifest(9));
    let (links, failed) = anna.list(Wanted::Renew);
    assert_eq!((links.len(), failed), (1, vec![String::from("azdrive-weblink-err-old-address")]));
    assert!(!t_text(&links[0].facts()).is_empty());
}
