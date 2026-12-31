use std::time::Instant;

use super::*;
use crate::contract::started::LineName;
use crate::init::between_programs::lines_of;
use azlin_proto::node_toml::NodeToml;

const NODE: &str =
    "node_id = 7\nseed = \"base64:AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=\"\ncontrol_token = \"t\"\n";
const NATIVE: &str = "[native]\naddress = \"127.0.0.1\"\nport = 0\n";
const OFFSITE: &str = "[offsite]\nurl = \"https://copy.example/dav/\"\n";

/// Programs that do nothing: `/bin/cat` ends at once, because it takes the word that it is started with for a file.
struct Bed {
    folder: tempfile::TempDir,
    beside: Vec<Supervisor>,
    between: Arc<Between>,
}

impl Bed {
    fn new() -> Bed {
        Bed {
            folder: tempfile::tempdir().unwrap(),
            beside: Vec::new(),
            between: Arc::default(),
        }
    }

    fn node_toml(&self) -> String {
        self.folder.path().join("node.toml").display().to_string()
    }

    fn disks(&self) -> Vec<String> {
        vec![self.folder.path().display().to_string()]
    }

    /// A store that was started with this node.toml. The folder of the test is its disk.
    fn store(&self, more: &str) -> Supervisor {
        std::fs::write(self.node_toml(), format!("{NODE}{more}")).unwrap();
        let store = Supervisor::s3d(&self.node_toml(), &self.disks(), &self.between);
        let mut store = store.for_a_test("/bin/cat");
        assert!(store.start());
        store
    }

    fn follows(&mut self, store: &Supervisor) {
        let node_toml = self.node_toml();
        follow_with(
            store,
            &mut self.beside,
            &node_toml,
            &self.between,
            |child| child.for_a_test("/bin/cat"),
        );
    }

    fn there(&self) -> Vec<Beside> {
        let mut there: Vec<Beside> = self
            .beside
            .iter()
            .filter(|child| !child.is_retired())
            .filter_map(Supervisor::is_beside)
            .collect();
        there.sort_unstable();
        there
    }

    /// Reaps what has ended, as the main loop does.
    fn reap(&mut self) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.beside.iter().any(|child| child.child.is_some()) {
            assert!(Instant::now() < until, "a child did not end");
            for child in &mut self.beside {
                let Some(pid) = child.child.as_ref().map(std::process::Child::id) else {
                    continue;
                };
                let pid = rustix::process::Pid::from_raw(pid as i32);
                let nohang = rustix::process::WaitOptions::NOHANG;
                if let Some((pid, status)) = rustix::process::waitpid(pid, nohang).unwrap() {
                    child.on_child_exit(pid.as_raw_nonzero().get(), status);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Whether this build has an address of its own for the control database, and so `rows` on every server.
fn rows() -> Vec<Beside> {
    let node = NodeToml::parse(NODE).unwrap();
    if lines_of(&node).contains(&LineName::Rows) {
        vec![Beside::Rows]
    } else {
        vec![]
    }
}

/// RED when a store gets a line and nobody stands at its other end, or when a program stays although node.toml does not name it any more: it would
/// keep the password for the other provider.
#[test]
fn the_programs_beside_the_store_follow_its_lines() {
    let mut bed = Bed::new();
    let store = bed.store(&format!("{NATIVE}{OFFSITE}"));
    bed.follows(&store);
    let all = [vec![Beside::Door], rows(), vec![Beside::Copy, Beside::Keys]].concat();
    assert_eq!(bed.there(), all);
    // a second look changes nothing, and neither does an end of the store
    bed.follows(&store);
    assert_eq!(bed.beside.len(), all.len());

    let store = bed.store(NATIVE);
    bed.follows(&store);
    let without_a_copy = [vec![Beside::Door], rows(), vec![Beside::Keys]].concat();
    assert_eq!(bed.there(), without_a_copy);
    assert_eq!(bed.beside.len(), all.len(), "it is still ending");
    bed.reap();
    bed.follows(&store);
    assert_eq!(bed.beside.len(), all.len() - 1);

    // and it comes back, once the old one is gone
    let store = bed.store(OFFSITE);
    bed.follows(&store);
    bed.reap();
    let store = bed.store(NATIVE);
    bed.follows(&store);
    bed.reap();
    bed.follows(&store);
    assert_eq!(bed.there(), without_a_copy);
}

/// RED when the program with the keys starts without a folder: it would begin with numbers in which no key is revoked. Its disk may be mounted
/// after the first try.
#[test]
fn the_program_with_the_keys_waits_for_a_disk() {
    let mut bed = Bed::new();
    std::fs::write(bed.node_toml(), NODE).unwrap();
    let store = Supervisor::s3d(&bed.node_toml(), &[], &bed.between);
    let mut store = store.for_a_test("/bin/cat");
    assert!(store.start());
    bed.follows(&store);
    let keys = |bed: &Bed| {
        let mut all = bed.beside.iter();
        all.position(|child| child.is_beside() == Some(Beside::Keys))
            .unwrap()
    };
    let at = keys(&bed);
    assert!(bed.beside[at].child.is_none() && bed.beside[at].next_due().is_some());

    store.set_data_dirs(&bed.disks());
    bed.follows(&store);
    assert!(bed.beside[at].start());
    let folder = bed.folder.path().join(".azlin-keys-7");
    assert!(folder.is_dir());
    let (settings, handed) = bed.beside[at].given_now().unwrap();
    let settings: crate::s3d::keyholder::program::KeysSettings =
        serde_json::from_slice(&settings).unwrap();
    assert_eq!(settings.folders, [folder]);
    assert_eq!(handed.lines.names(), [LineName::Keys]);
}

/// A store that cannot start says nothing about its lines. RED when the door ends then: its clients would hear nothing at all instead of a word that
/// sends them to another server.
#[test]
fn the_others_wait_for_a_store_that_is_down() {
    let mut bed = Bed::new();
    let store = bed.store(NATIVE);
    bed.follows(&store);
    let before = bed.there();
    assert_eq!(before.first(), Some(&Beside::Door));
    let down = Supervisor::s3d(&bed.node_toml(), &[], &bed.between);
    bed.follows(&down);
    assert_eq!(bed.there(), before);
}

#[test]
fn the_door_counts_as_down_until_it_has_its_sockets() {
    let mut children = Children::new("/nonexistent/node.toml");
    assert_eq!(children.door(), Door::NotAskedFor);
    let door = Supervisor::beside(Beside::Door, "/nonexistent/node.toml", &children.between);
    children.beside.push(door);
    assert_eq!(children.door(), Door::Down);
    assert_eq!(children.all().count(), 1);
}
