//! init's half of an order. The program is a thread of the test, or an answer that stands ready.

use azlin_orders::{read_answer, HexBytes};
use azlin_proto::node_toml::{Vswitch, DEFAULT_VSWITCH_MTU};

use super::program::Init as _;
use super::*;
use crate::contract::orders::passed_on::order_file;
use crate::contract::orders::PrivateNet;
use crate::s3d::admin::Files;

/// A program that gives the same answer to every order.
struct Answers {
    folder: PathBuf,
    says: Result<&'static str, &'static str>,
    asked: Vec<What>,
    /// Which orders still lay there when the program began.
    lay_there: Vec<PathBuf>,
}

impl Site for Answers {
    fn task(&mut self, what: What) -> Result<(End, NodeTomlIs), String> {
        self.asked.push(what);
        self.lay_there.extend(waiting(&self.folder));
        let line = self.says?;
        let end = End {
            answer: Some(line.to_string()),
            waits: Waits::Nothing,
            salt: None,
        };
        Ok((end, NodeTomlIs::AsBefore))
    }

    fn tell_salt(&mut self, _: &str) {}
}

struct Folder {
    folder: tempfile::TempDir,
    program: Answers,
}

impl Folder {
    fn new(says: Result<&'static str, &'static str>) -> Folder {
        let folder = tempfile::tempdir().unwrap();
        let program = Answers {
            folder: folder.path().to_path_buf(),
            says,
            asked: Vec::new(),
            lay_there: Vec::new(),
        };
        Folder { folder, program }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    /// The storage passes an order on.
    fn passes(&self, id: &str, byte: u8) -> PassedOn {
        let passed = PassedOn {
            connected: None,
            keys: Vec::new(),
            order: HexBytes(vec![byte]),
        };
        let text = serde_json::to_vec(&passed).unwrap();
        std::fs::write(order_file(self.path(), id), text).unwrap();
        passed
    }

    fn look(&mut self) -> Looked {
        let folder = self.path().to_path_buf();
        look_after_in(&folder, &mut self.program)
    }

    fn answer(&self, id: &str) -> Option<String> {
        std::fs::read_to_string(answer_file(self.path(), id)).ok()
    }

    fn refused(&self, id: &str) -> Ended<(), ()> {
        read_answer(self.answer(id).unwrap().as_bytes()).unwrap()
    }
}

/// Otherwise an order would be carried out once more after a crash in the middle of it.
#[test]
fn an_order_is_gone_before_it_is_carried_out() {
    let mut folder = Folder::new(Ok("the answer"));
    let first = folder.passes("a1", 1);
    let second = folder.passes("a2", 2);
    let nothing = Looked {
        waits: Waits::Nothing,
        node_toml: NodeTomlIs::AsBefore,
    };
    assert_eq!(folder.look(), nothing);
    assert_eq!(folder.program.asked, [What::CarryOut(first)]);
    assert_eq!(folder.program.lay_there, [order_file(folder.path(), "a2")]);
    assert_eq!(folder.answer("a1").as_deref(), Some("the answer"));

    folder.look();
    folder.look();
    let asked = &folder.program.asked[1..];
    assert_eq!(asked, [What::CarryOut(second), What::LookAfter]);
}

/// Somebody has taken the storage over and puts other things into the folder. A pipe would hold init up for ever, and a link would show another file.
#[test]
fn a_pipe_and_a_link_among_the_orders_are_thrown_away() {
    let mut folder = Folder::new(Ok("the answer"));
    let at = |id: &str| order_file(folder.path(), id);
    let (kind, mode) = (
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o644),
    );
    rustix::fs::mknodat(rustix::fs::CWD, at("1-pipe"), kind, mode, 0).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", at("2-link")).unwrap();
    std::fs::create_dir(at("3-folder")).unwrap();
    std::fs::write(at("4-other"), "not an order").unwrap();
    let real = folder.passes("5-real", 5);

    folder.look();
    assert_eq!(folder.program.asked, [What::LookAfter]);
    let unreadable = Refusal::Unreadable(Part::Order);
    assert_eq!(folder.refused("4-other"), Ended::Refused(unreadable));
    folder.look();
    assert_eq!(folder.program.asked[1..], [What::CarryOut(real)]);
    assert!(Path::new("/etc/passwd").exists());
}

/// The program may have written a new network before it was gone. So nobody says that the order was not carried out, and init looks again.
#[test]
fn when_the_program_is_lost_nobody_knows_what_became_of_the_order() {
    let mut folder = Folder::new(Err("it was killed"));
    folder.passes("a1", 1);
    let looked = folder.look();
    assert_eq!(folder.refused("a1"), Ended::NotKnown(Unsure::NoAnswer));
    assert_eq!(looked.waits, Waits::AChange);
    assert_eq!(looked.node_toml, NodeTomlIs::Written);
}

#[test]
fn an_answer_that_nobody_took_goes_away() {
    let mut folder = Folder::new(Ok("the answer"));
    let old = SystemTime::now() - KEEPS_ANSWERS - Duration::from_secs(1);
    for id in ["old", "new"] {
        std::fs::write(answer_file(folder.path(), id), id).unwrap();
    }
    let file = std::fs::File::options()
        .write(true)
        .open(answer_file(folder.path(), "old"))
        .unwrap();
    file.set_modified(old).unwrap();
    folder.look();
    assert_eq!(folder.answer("old"), None);
    assert_eq!(folder.answer("new").as_deref(), Some("new"));
}

#[test]
fn a_server_whose_node_toml_is_elsewhere_takes_no_order() {
    let folder = Folder::new(Ok("the answer"));
    folder.passes("a1", 1);
    let looked = look_after_in(folder.path(), &mut Nowhere);
    let no = Refusal::State(StatePart::Folder);
    assert_eq!(folder.refused("a1"), Ended::Refused(no));
    // init does not come back every minute for nothing
    assert_eq!(looked.waits, Waits::Nothing);
}

/// Without an order init looks once at its start, and then only as long as a change waits.
#[test]
fn init_looks_again_as_long_as_a_change_waits() {
    let start = Instant::now();
    let mut orders = Orders::at_the_start(start);
    assert!(orders.due(start));
    // the worker has it, and an answer that never comes is no reason to stop
    orders.asked(start);
    assert!(!orders.due(start));
    assert!(orders.due(start + LOOKS_AGAIN));
    orders.done(Waits::AChange, start);
    assert!(orders.due(start + LOOKS_AGAIN));
    orders.done(Waits::Nothing, start);
    assert!(!orders.due(start + LOOKS_AGAIN * 100));
}

// ---- what the program wants ----------------------------------------------------------------------------------------------------

fn network() -> NetChange {
    NetChange::Vswitch(PrivateNet::Is(Vswitch {
        vlan_id: 7,
        address: "10.1.0.7/24".into(),
        mtu: DEFAULT_VSWITCH_MTU,
        iface: None,
    }))
}

/// A server with one node.toml.
struct OneFile(PathBuf);

impl ChangeSite for OneFile {
    fn targets(&mut self) -> Result<Files, String> {
        Ok(Files::only(&self.0))
    }

    fn keep_copy(&mut self) {}

    fn release(&mut self) {}
}

const NODE: &str = "# the first server\nnode_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n";

#[test]
fn a_change_goes_into_the_node_toml_and_out_of_it() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("node.toml");
    std::fs::write(&file, NODE).unwrap();
    let mut site = OneFile(file.clone());
    let is = || std::fs::read_to_string(&file).unwrap();
    let before = NetSettings::of(&NodeToml::parse(NODE).unwrap());
    let to = network();
    let source = Some(Source::Esp);

    assert_eq!(write(&to, Kind::Customers, source, &mut site), Ok(1));
    let there = NetSettings::of(&NodeToml::parse(&is()).unwrap());
    assert_eq!(there, before.clone().with(&to));
    assert!(is().starts_with("# the first server\n"));

    let back = to.back(&before);
    assert_eq!(write(&back, Kind::Customers, source, &mut site), Ok(1));
    let there = NetSettings::of(&NodeToml::parse(&is()).unwrap());
    assert_eq!(there, before);
}

/// The program reads what strangers wrote. Somebody who takes it over with that still opens no server that has files of customers.
#[test]
fn init_never_takes_the_firewall_of_a_customers_server_down() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("node.toml");
    std::fs::write(&file, NODE).unwrap();
    let off = NetChange::Firewall(Filter::Off);
    let source = Some(Source::Esp);
    let mut site = OneFile(file.clone());
    assert!(write(&off, Kind::Customers, source, &mut site).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), NODE);

    assert_eq!(write(&off, Kind::Development, source, &mut site), Ok(1));
}

/// What init is asked, one after the other.
#[derive(Default)]
struct Hears(Vec<NetChange>);

impl Does for Hears {
    fn write(&mut self, change: &NetChange) -> Wrote {
        self.0.push(change.clone());
        Wrote::No {
            why: "the disk is full".into(),
        }
    }

    fn net(&mut self) -> Net {
        Some(Box::default())
    }
}

fn a_task() -> Task {
    Task {
        server: "0b".repeat(48),
        root: None,
        kind: Kind::Customers,
        boot: Boot("1".into()),
        net: NetSettings {
            filter: Filter::On,
            private: PrivateNet::None,
        },
        what: What::LookAfter,
    }
}

/// Talks with `program`, which has the other end of the line and the task.
fn talks_with(
    does: &mut Hears,
    program: impl FnOnce(Line, Task) + Send + 'static,
) -> io::Result<End> {
    let (line, theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || {
        let mut line = Line::new(theirs, None);
        let task = line.hear().unwrap();
        program(line, task);
    });
    let said = talk(
        Line::new(line, Some(Duration::from_secs(20))),
        &a_task(),
        does,
    );
    program.join().unwrap();
    said
}

#[test]
fn init_does_what_the_program_wants_and_says_what_came_of_it() {
    let end = End {
        answer: Some("the answer".into()),
        waits: Waits::AChange,
        salt: None,
    };
    let (mut does, last) = (Hears::default(), end.clone());
    let said = talks_with(&mut does, move |mut line, task| {
        assert_eq!(task, a_task());
        assert_eq!(line.net(), Some(Box::default()));
        let why = "the disk is full".to_string();
        assert_eq!(line.write(&network()), Wrote::No { why });
        line.say(&Wants::End(last)).unwrap();
    });
    assert_eq!(said.unwrap(), end);
    assert_eq!(does.0, [network()]);
}

#[test]
fn a_program_that_asks_without_an_end_is_not_heard_for_ever() {
    let said = talks_with(&mut Hears::default(), |mut line, _| {
        // it ends when init has hung up
        while line.net().is_some() {}
    });
    assert_eq!(said.unwrap_err().kind(), io::ErrorKind::Other);
}
