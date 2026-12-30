//! Somebody whose program was changed. They have a right (to read, to comment, to write) and use the parts of the
//! library as they like. What they type is taken from their own characters: none of them may ever show in anybody's
//! document, unless they were allowed to write it.

use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

use azlin_space_kit::{Answer, FrameKeys, Question};
use azlin_together::{
    doc_sync::{
        Added, Attrs, Device, Entry, Journal, LinkError, Links, Log, Message, Peers, Person, Rights, Role, Session, Store,
    },
    invite::Invite,
    Document, Setup,
};
use azul_room_core::find::Place;

use crate::{
    hands::{body, code, ALL},
    net::{self, random, Event, Net},
    person::{endpoint_key, get, guest_number, noise, num, open, wall_ms, Args},
};

/// A world in which this person may do everything.
#[derive(Default)]
struct Mine {
    said: Vec<Vec<u8>>,
    inbox: VecDeque<(Person, Vec<u8>)>,
}

struct All;

impl Rights for All {
    fn latest(&self) -> u64 {
        1
    }
    fn role(&self, _: Person, _: u64) -> Option<Role> {
        Some(Role::Manage)
    }
    fn released_level(&self) -> u16 {
        0
    }
}

struct Nowhere;

impl Log for Nowhere {
    fn read(&mut self, _: u64, _: usize) -> Result<Vec<Entry>, LinkError> {
        Err(LinkError(String::new()))
    }
    fn add(&mut self, _: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }
    fn added(&mut self) -> Added {
        Added::Counts
    }
}

impl Store for Nowhere {
    fn list(&mut self) -> Result<Vec<String>, LinkError> {
        Err(LinkError(String::new()))
    }
    fn get(&mut self, _: &str) -> Result<Option<Vec<u8>>, LinkError> {
        Err(LinkError(String::new()))
    }
    fn put(&mut self, _: &str, _: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }
    fn remove(&mut self, _: &str) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }
}

impl Journal for Nowhere {
    fn load(&mut self) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), LinkError> {
        Ok((None, None))
    }
    fn save_state(&mut self, _: &[u8]) -> Result<(), LinkError> {
        Ok(())
    }
    fn save_steps(&mut self, _: &[u8]) -> Result<(), LinkError> {
        Ok(())
    }
}

struct Clock(u64);

impl Device for Clock {
    fn now(&self) -> u64 {
        wall_ms()
    }
    fn random(&mut self) -> u64 {
        random(&mut self.0)
    }
}

impl Peers for Mine {
    fn send(&mut self, message: &[u8]) {
        self.said.push(message.to_vec());
    }
    fn next(&mut self) -> Option<(Person, Vec<u8>)> {
        self.inbox.pop_front()
    }
}

/// Steps in the name of `who`, as a program makes them that asks nobody.
fn forge(session: &mut Session, mine: &mut Mine, clock: &mut Clock, text: &str) -> Vec<Vec<u8>> {
    let _ = session.replica.edit(wall_ms(), false, |e| e.text(&body(), 0, text, &Attrs::default()));
    let mut links = Links { log: &mut Nowhere, rights: &All, peers: mine, store: &mut Nowhere, journal: &mut Nowhere, device: clock };
    session.tick(&mut links);
    let steps = std::mem::take(&mut mine.said);
    steps.into_iter().filter(|s| matches!(Message::decode(s), Ok(Message::Change(_)))).collect()
}

fn begin(who: Person, clock: &mut Clock) -> Session {
    let mut mine = Mine::default();
    let mut links =
        Links { log: &mut Nowhere, rights: &All, peers: &mut mine, store: &mut Nowhere, journal: &mut Nowhere, device: clock };
    Session::open(who, &mut links).expect("a session")
}

fn frame(doc: &[u8; 16], what: u8, rest: &[u8]) -> Arc<[u8]> {
    [&[15, 1][..], doc, &[what], rest].concat().into()
}

/// What an answer to a question that should have none is worth.
fn is_given(bytes: &[u8]) -> bool {
    matches!(Answer::decode(bytes), Some(Answer::Piece { bytes, .. }) if !bytes.is_empty())
}

pub fn run(args: &Args) {
    let dir = PathBuf::from(get(args, "dir"));
    std::fs::create_dir_all(&dir).expect("a folder");
    let rt = net::runtime();
    let (endpoint, place) = net::bind(&rt, endpoint_key(&dir), net::ALPN, true);
    let me = *endpoint.id().as_bytes();
    let mut net = Net::new(rt, endpoint, noise(args), num(args, "seed", 1));
    let kind = get(args, "rogue").to_string();
    let start = num(args, "start", wall_ms());
    let until = start + num(args, "secs", 60) * 1000;
    let index = num(args, "index", 0) as u32;
    let size = ALL / num(args, "of", 20) as u32;
    let mut next = index * size;
    let mut clock = Clock(num(args, "seed", 1) ^ 0xbad);
    let guest = guest_number(&dir);
    // Somebody invited knows the secret and the host; the others open the document from the drive.
    let invite = args.get("invite").and_then(|i| Invite::read(i));
    let mut doc: Option<Document> = None;
    let mut opener = match &invite {
        Some(_) => None,
        None => match open(args, &dir, &net, &place, &Arc::new(AtomicBool::new(false))).setup {
            Setup::Drive(open) => Some(open),
            Setup::Invited { .. } => None,
        },
    };
    let mut others: Vec<Place> = invite.iter().flat_map(|i| i.places.clone()).collect();
    let mut up: BTreeMap<u64, [u8; 32]> = BTreeMap::new();
    let (mut looked, mut spoke, mut dialed) = (0u64, 0u64, 0u64);
    let mut sessions: Vec<Session> = Vec::new();
    let mut mine = Mine::default();
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    let mut asked: BTreeMap<u32, &'static str> = BTreeMap::new();
    let mut id = 1u32;
    let folder = invite.as_ref().and_then(|i| Document::id_of_link(&i.secret).ok());
    while wall_ms() < until {
        let now = wall_ms();
        if let (None, Some(open)) = (&doc, &mut opener) {
            doc = open().ok();
        }
        if let Some(doc) = &mut doc {
            if now - looked > 5_000 {
                looked = now;
                let _ = doc.refresh();
                let here = doc.here(&me).unwrap_or_default();
                others = here.iter().filter_map(|h| Place::read(&h.word)).collect();
            }
        }
        if now - dialed > 3_000 {
            dialed = now;
            for other in &others {
                if !up.values().any(|n| Place::read(&other.node).is_some() && hex(n) == other.node) {
                    net.dial(other);
                }
            }
        }
        while let Some(event) = net.next(Duration::from_millis(20)) {
            match event {
                Event::Up { handle, node } => {
                    up.insert(handle, node);
                    *counts.entry("connected").or_default() += 1;
                    let proof = match (&doc, &invite) {
                        (Some(doc), _) => doc.prove(&me, &node),
                        (None, Some(invite)) => Document::prove_link(&invite.secret, guest, &me, &node),
                        _ => continue,
                    };
                    let of = folder.or_else(|| doc.as_ref().map(Document::id)).unwrap_or_default();
                    let hello = frame(&of, 0, &proof.expect("a proof"));
                    for _ in 0..3 {
                        net.send(handle, &hello, true);
                    }
                }
                Event::Down { handle } => {
                    up.remove(&handle);
                    *counts.entry("put out").or_default() += 1;
                }
                Event::Message { bytes, .. } => {
                    if let (Some(3), Some(id)) = (bytes.get(18), bytes.get(19..23)) {
                        let id = u32::from_le_bytes(id.try_into().expect("four"));
                        if let Some(what) = asked.remove(&id) {
                            let given = is_given(&bytes[23..]);
                            *counts.entry(if given { "GIVEN" } else { "not given" }).or_default() += 1;
                            if given {
                                println!("GIVEN {what}");
                            }
                        }
                    }
                }
            }
            if wall_ms() > now + 200 {
                break;
            }
        }
        if now < start || now - spoke < 1_000 {
            continue;
        }
        spoke = now;
        let handles: Vec<u64> = up.keys().copied().collect();
        if let Some(doc) = &doc {
            let of = doc.id();
            let keys: FrameKeys = doc.frame_keys();
            if sessions.is_empty() {
                sessions.push(begin(Person(doc.person()), &mut clock));
                // And somebody else's name.
                let other = doc.devices().into_iter().map(|d| d.1).find(|p| *p != doc.person()).unwrap_or([9; 16]);
                sessions.push(begin(Person(other), &mut clock));
            }
            let mut steps = Vec::new();
            for session in &mut sessions {
                let text: String = (next..next + 3).map(code).collect();
                next = (next + 3).min((index + 1) * size - 4);
                steps.extend(forge(session, &mut mine, &mut clock, &text));
            }
            // (Who may write says nothing in their own name here: that would be allowed.)
            let skip = usize::from(kind == "noise");
            for step in steps.iter().skip(skip) {
                if let Ok(sealed) = keys.seal(&me, &[&[2][..], step].concat()) {
                    let bytes = frame(&of, 1, &sealed);
                    handles.iter().for_each(|h| net.send(*h, &bytes, true));
                    *counts.entry("steps").or_default() += handles.len() as u64;
                }
            }
            if kind == "noise" {
                for n in 0..400u64 {
                    let mut junk: Vec<u8> = (0..random(&mut clock.0) % 300).map(|_| random(&mut clock.0) as u8).collect();
                    let bytes: Arc<[u8]> = match n % 5 {
                        0 => junk.into(),
                        1 => frame(&of, 1, &junk),
                        2 => {
                            // Sealed rightly, and rubbish inside; now and then a real step with one byte changed.
                            if let Some(step) = steps.get(1).filter(|_| n % 2 == 0) {
                                junk = [&[2][..], step].concat();
                                let at = random(&mut clock.0) as usize % junk.len();
                                junk[at] ^= 1 << (random(&mut clock.0) % 8);
                            } else {
                                junk.insert(0, 1 + (n % 2) as u8);
                            }
                            frame(&of, 1, &keys.seal(&me, &junk).unwrap_or_default())
                        }
                        3 => frame(&of, (random(&mut clock.0) % 9) as u8, &junk),
                        _ if n == 4 => vec![0xff; 3 << 20].into(),
                        _ => frame(&[7; 16], 1, &junk),
                    };
                    handles.iter().for_each(|h| net.send(*h, &bytes, true));
                }
                *counts.entry("rubbish").or_default() += 400 * handles.len() as u64;
            }
        }
        if let (Some(of), "hostile") = (folder, kind.as_str()) {
            // To the host: other names, other documents' things, a flood.
            let path = |name: &str| {
                let mut q = Question::Snapshots.encode(0);
                q[0] = 7;
                q.extend_from_slice(name.as_bytes());
                q
            };
            let odd: Vec<(&'static str, Vec<u8>)> = vec![
                ("a path up", path("../../../../people/000000000000.json")),
                ("a path from the root", path("/etc/passwd")),
                ("a path with the right end", path("../k/00000001.json")),
                ("a link in the folder", Question::Line(999).encode(0)),
                ("a link among the words", Question::Note([0xab; 16]).encode(0)),
                ("a kind that is none", vec![77; 40]),
                ("a line of rubbish", Question::AddLine(1_000_000, vec![1; 90_000]).encode(0)),
                ("somebody's line again", Question::AddLine(3, vec![2; 300]).encode(0)),
                ("too long a question", vec![10; 300_000]),
            ];
            let flood = (0..600).map(|n| ("flood", Question::People(n + 1_000).encode(n)));
            for (what, question) in odd.into_iter().chain(flood) {
                for handle in &handles {
                    id = id.wrapping_add(1);
                    asked.insert(id, what);
                    net.send(*handle, &frame(&of, 2, &[&id.to_le_bytes()[..], &question].concat()), true);
                }
                *counts.entry("questions").or_default() += handles.len() as u64;
            }
            while asked.len() > 50_000 {
                asked.pop_first();
            }
        }
    }
    let mut out = format!("name {}\nrogue {kind}\nindex {index}\n", get(args, "name"));
    for (what, n) in &counts {
        out.push_str(&format!("did {n} {what}\n"));
    }
    std::fs::write(dir.join("final"), out).expect("written");
    println!("DONE {counts:?}");
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
