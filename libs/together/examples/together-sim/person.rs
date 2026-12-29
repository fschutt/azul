//! One person at one computer, from opening the document to closing it.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc, Mutex},
    time::Duration,
};

use azlin_run_program::process::{Process, What};
use azlin_space_kit::{Host, Role, Service, ServiceFolder, Space};
use azlin_together::{
    doc_sync::{Cursor, Standing},
    invite::Invite,
    Document, Folder, Right, Setup, Together,
};
use azul_room_core::find::Place;
use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    meta::RestoreSource,
    Drive, DriveError,
};

use crate::{
    drive::FarDrive,
    hands::{body, elements, number, Hands},
    net::{self, Event, Net, Noise},
};

pub type Args = BTreeMap<String, String>;

pub fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The keys of a device in a file: it outlives the program, as a keyring does. Test keys only.
pub struct FileKeyring(PathBuf, Mutex<()>);

impl FileKeyring {
    fn all(&self) -> BTreeMap<String, String> {
        let text = std::fs::read_to_string(&self.0).unwrap_or_default();
        text.lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (k.to_string(), v.replace("\\n", "\n"))).collect()
    }

    fn put(&self, all: &BTreeMap<String, String>) {
        let text: String = all.iter().map(|(k, v)| format!("{k}\t{}\n", v.replace('\n', "\\n"))).collect();
        std::fs::write(&self.0, text).expect("the keys are kept");
    }
}

impl KeyringStore for FileKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let _held = self.1.lock();
        Ok(self.all().get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        let _held = self.1.lock();
        let mut all = self.all();
        all.insert(key.to_string(), secret.to_string());
        self.put(&all);
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        let _held = self.1.lock();
        let mut all = self.all();
        all.remove(key);
        self.put(&all);
        Ok(())
    }
}

pub fn get<'a>(args: &'a Args, key: &str) -> &'a str {
    args.get(key).map_or("", String::as_str)
}

pub fn num(args: &Args, key: &str, or: u64) -> u64 {
    args.get(key).and_then(|v| v.parse().ok()).unwrap_or(or)
}

pub fn host(drive: Arc<dyn Drive>, dir: &Path, name: &str) -> Host {
    Host {
        drive,
        keyring: Arc::new(FileKeyring(dir.join("keys"), Mutex::new(()))),
        state: dir.join("space"),
        service: String::from("sim"),
        device: name.to_string(),
        cache: None,
        // gate:restore-none allow: the test's drive has no token server to ask [X-DELTA-AZDRIVE-SYNC-3]
        restore: RestoreSource::none("the test's drive has no token server to ask"),
        link_base: String::from("sim"),
        recheck: Duration::from_secs(2),
    }
}

/// The key of this device's connections, kept.
pub fn endpoint_key(dir: &Path) -> [u8; 32] {
    let at = dir.join("endpoint");
    if let Ok(bytes) = std::fs::read(&at) {
        return bytes.try_into().expect("32 bytes");
    }
    let mut key = [0u8; 32];
    azul_room_core::crypto::random_bytes(&mut key).expect("random bytes");
    std::fs::write(&at, key).expect("the key is kept");
    key
}

pub fn wait_for<T>(what: &str, secs: u64, mut look: impl FnMut() -> Option<T>) -> T {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(out) = look() {
            return out;
        }
        assert!(std::time::Instant::now() < end, "waited {secs} s for {what}");
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn role(word: &str) -> Role {
    if word == "read" { Role::Viewer } else { Role::Editor }
}

/// The one who begins: makes the space, lets the members in, makes the links.
fn begin(args: &Args, drive: &Arc<dyn Drive>, dir: &Path, place: &Place) -> Space {
    let service = Service::connect(host(Arc::clone(drive), dir, get(args, "name")), get(args, "name")).expect("an account");
    let space = service.space("sim", true).expect("a space");
    if drive.head("sim/ready").is_ok() {
        return space;
    }
    let members: Vec<(&str, &str)> = get(args, "members").split(',').filter_map(|m| m.split_once(':')).collect();
    for (name, _) in &members {
        let code = service.invite_member(name).expect("a code");
        drive.put(&format!("sim/code/{name}"), code.as_bytes()).expect("the code is there");
    }
    for (name, word) in &members {
        wait_for(name, 120, || service.members().ok()?.iter().any(|m| m.name == *name).then_some(()));
        space.grant(name, role(word)).expect("a role");
    }
    let mut doc = space.document("letter").expect("a document");
    for (word, right) in [("edit", Right::Edit), ("stop", Right::Edit), ("read", Right::Read), ("comment", Right::Comment)] {
        let link = doc.make_link(right, 0).expect("a link");
        let invite = Invite { places: vec![place.clone()], secret: link.secret.to_string() };
        std::fs::write(dir.join(format!("invite-{word}")), format!("{}\n{}", invite.text(), link.id)).expect("written");
        drive.put(&format!("sim/link/{word}"), invite.text().as_bytes()).expect("the link is there");
    }
    drive.put("sim/ready", b"yes").expect("ready");
    space
}

/// What somebody opens the document with, and what they can do to the rights.
pub struct Opened {
    pub setup: Setup,
    pub space: Option<Space>,
    pub drive: Option<Arc<dyn Drive>>,
}

pub fn guest_number(dir: &Path) -> [u8; 16] {
    let key = endpoint_key(dir);
    let mut guest = [0u8; 16];
    guest.copy_from_slice(&key[..16]);
    guest.iter_mut().for_each(|b| *b ^= 0x5a);
    guest
}

pub fn open(args: &Args, dir: &Path, net: &Net, place: &Place, off: &Arc<AtomicBool>) -> Opened {
    let drive: Option<Arc<dyn Drive>> = if let Some(word) = args.get("drive") {
        let place = Place::read(word.trim()).expect("the place of the drive");
        Some(Arc::new(FarDrive {
            rt: Arc::clone(&net.rt),
            endpoint: net.endpoint.clone(),
            addr: net::address(&place).expect("an address"),
            conn: Mutex::new(None),
            off: Arc::clone(off),
        }))
    } else if get(args, "as") == "host" {
        Some(Arc::new(ServiceFolder::new(dir.join("folder"))))
    } else {
        None
    };
    let name = get(args, "name");
    match (get(args, "as"), &drive) {
        ("host" | "manager", Some(drive)) => {
            let space = Arc::new(begin(args, drive, dir, place));
            let there = Arc::clone(&space);
            let setup = Setup::Drive(Box::new(move || there.document("letter")));
            let again = Service::connect(host(Arc::clone(drive), dir, name), name).and_then(|s| s.space("sim", false));
            Opened { setup, space: again.ok(), drive: Some(Arc::clone(drive)) }
        }
        ("member", Some(drive)) => {
            let there = Arc::clone(drive);
            let (dir, name) = (dir.to_path_buf(), name.to_string());
            let setup = Setup::Drive(Box::new(move || {
                let host = host(Arc::clone(&there), &dir, &name);
                let joined = dir.join("joined");
                let service = if joined.exists() {
                    Service::connect(host, &name)?
                } else {
                    let code = there.get(&format!("sim/code/{name}"))?;
                    let service = Service::join(host, &String::from_utf8_lossy(&code))?;
                    let _ = std::fs::write(&joined, "");
                    service
                };
                service.space("sim", false)?.document("letter")
            }));
            Opened { setup, space: None, drive: Some(Arc::clone(drive)) }
        }
        ("link", Some(drive)) => {
            // Somebody with a permission link who reads the drive.
            let (there, guest, word) = (Arc::clone(drive), guest_number(dir), get(args, "link").to_string());
            let setup = Setup::Drive(Box::new(move || {
                let invite = there.get(&format!("sim/link/{word}"))?;
                let invite = Invite::read(&String::from_utf8_lossy(&invite)).ok_or_else(|| DriveError::Protocol("no link".into()))?;
                Document::open_link(Arc::clone(&there), &invite.secret, guest)
            }));
            Opened { setup, space: None, drive: Some(Arc::clone(drive)) }
        }
        _ => {
            let invite = Invite::read(get(args, "invite")).expect("an invitation");
            Opened { setup: Setup::Invited { secret: invite.secret, places: invite.places, guest: guest_number(dir) }, space: None, drive: None }
        }
    }
}

fn span(args: &Args, key: &str) -> Option<(u64, u64)> {
    let (a, b) = args.get(key)?.split_once('-')?;
    Some((a.parse::<u64>().ok()? * 1000, b.parse::<u64>().ok()? * 1000))
}

fn memory_kb() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let value = |key: &str| {
        let line = text.lines().find(|l| l.starts_with(key))?;
        line.split_whitespace().nth(1)?.parse().ok()
    };
    (value("VmRSS:").unwrap_or(0), value("VmHWM:").unwrap_or(0))
}

pub fn noise(args: &Args) -> Noise {
    if get(args, "noise") == "off" {
        return Noise { lost: 0, doubled: 0, late: 0, from: 0, to: 1 };
    }
    Noise { lost: 20, doubled: 20, late: 10, from: 20, to: 300 }
}

pub fn run(args: &Args) {
    let dir = PathBuf::from(get(args, "dir"));
    std::fs::create_dir_all(&dir).expect("a folder");
    let begun = wall_ms();
    let rt = net::runtime();
    // (Whoever has a link calls, and needs no relay of their own for it.)
    let (endpoint, mut place) = net::bind(&rt, endpoint_key(&dir), net::ALPN, get(args, "as") != "invited");
    let seed = num(args, "seed", 1);
    let index = num(args, "index", 0) as u32;
    let mut net = Net::new(rt, endpoint, noise(args), seed ^ u64::from(index));
    let off = Arc::new(AtomicBool::new(false));
    let opened = open(args, &dir, &net, &place, &off);
    std::fs::write(dir.join("place"), place.word()).expect("written");
    let start = num(args, "start", begun);
    let until = start + num(args, "secs", 60) * 1000;
    let end = until + num(args, "settle", 60) * 1000;
    let mut hands = Hands::new(seed, index, num(args, "of", 20) as u32, &dir);
    let files = Folder::new(&dir.join("own")).expect("a folder");
    let mut it = Together::open(opened.setup, get(args, "name"), Box::new(files)).expect("it opens");
    it.ready(place.clone());
    let writes = !matches!(get(args, "hands"), "none");
    let away = span(args, "off");
    let kill = args.get("kill").and_then(|k| k.parse::<u64>().ok()).map(|k| start + k * 1000).filter(|_| !dir.join("killed").exists());
    // What the one who manages does to the rights: `what:who@second`.
    let mut plan: Vec<(u64, String, String)> = get(args, "plan")
        .split(',')
        .filter_map(|p| {
            let (what, at) = p.split_once('@')?;
            let (what, who) = what.split_once(':')?;
            Some((start + at.parse::<u64>().ok()? * 1000, what.to_string(), who.to_string()))
        })
        .collect();
    let (mut changed, mut looked, mut first, mut right, mut saved_at) = (false, 0u64, None, None, 0u64);
    // How long what was written waited until it was in the log.
    let mut waited: Vec<u64> = Vec::new();
    let mut session = 0u64;
    let (mut newest, mut unlogged) = (0u64, std::collections::VecDeque::<(u64, u64)>::new());
    let (mut most_kb, mut told, mut standing) = (0u64, 0u64, String::new());
    let mut handles: BTreeMap<u64, [u8; 32]> = BTreeMap::new();
    println!("PLACE {}", place.word());
    loop {
        let now = wall_ms();
        if kill.is_some_and(|at| now >= at) {
            std::fs::write(dir.join("killed"), now.to_string()).expect("written");
            // As if the program or the computer broke down: nothing is closed.
            let _ = Process::of(std::process::id()).map(|here| here.end(What::TheProcess));
            std::thread::sleep(Duration::from_secs(5));
        }
        let is_away = away.is_some_and(|(a, b)| (start + a..start + b).contains(&now));
        if is_away != net.is_off() {
            off.store(is_away, std::sync::atomic::Ordering::Relaxed);
            net.set_off(is_away);
            hands.say(format!("# {} {now}", if is_away { "off" } else { "on" }));
        }
        let mut busy = false;
        if writes && now >= start && now < until && hands.is_due(now) && it.document().is_some() {
            if hands.act(&mut it, now) {
                it.pointer = Some(((now % 700) as i32, (now % 900) as i32));
            }
            busy = true;
        }
        if place.relay.is_none() {
            let found = net::place(&net.endpoint);
            if found.relay.is_some() {
                std::fs::write(dir.join("place"), found.word()).expect("written");
                it.ready(found.clone());
                place = found;
            }
        }
        let report = it.tick(now);
        hands.saved();
        changed |= report.changed;
        if let Some(me) = it.document().map(|d| d.me().session).filter(|s| *s != session) {
            session = me;
            hands.say(format!("# session {me:x} {now}"));
        }
        if report.right != right {
            right = report.right;
            hands.say(format!("# right {right:?} {now}"));
        }
        if !report.alone && first.is_none() {
            first = Some(now);
            hands.say(format!("# first {} {now}", now - begun));
        }
        if report.standing == Standing::Saved {
            saved_at = now;
        }
        if let Some((logged, made)) = it.document().map(|d| d.logged()) {
            if made < newest {
                // Another session: its steps have numbers of their own.
                unlogged.clear();
            }
            if made != newest && !is_away {
                unlogged.push_back((made, now));
            }
            newest = made;
            while unlogged.front().is_some_and(|(n, _)| *n <= logged) {
                waited.extend(unlogged.pop_front().map(|(_, at)| now - at));
            }
            if is_away {
                unlogged.clear();
            }
        }
        standing = format!("{:?}", report.standing);
        if changed && now - looked >= 50 {
            hands.look(&it, now);
            (changed, looked) = (false, now);
        }
        for send in it.take_out() {
            net.send(send.handle, &send.bytes, send.lasting);
        }
        for place in it.take_dials() {
            net.dial(&place);
        }
        for handle in it.take_hangups() {
            net.hang_up(handle);
        }
        for (at, what, who) in plan.iter().filter(|p| p.0 <= now) {
            hands.say(format!("# {what} {who} {now} {at}"));
            match (what.as_str(), &opened.space) {
                ("revoke", Some(space)) => drop(space.revoke(who).expect("revoked")),
                ("view", Some(space)) => space.grant(who, Role::Viewer).expect("another role"),
                ("stop", _) => {
                    let invite = std::fs::read_to_string(dir.join(format!("invite-{who}"))).expect("a link");
                    let id = invite.lines().nth(1).expect("its id").to_string();
                    it.change_rights(move |doc| doc.stop_link(&id));
                }
                _ => panic!("no such plan: {what}"),
            }
            if what != "stop" {
                it.change_rights(|_| Ok(()));
            }
        }
        plan.retain(|p| p.0 > now);
        // Until something comes, or the next key.
        let next = if busy { now } else { hands.wait_until().max(start) };
        let wait = next.saturating_sub(now).clamp(1, if changed { 20 } else { 100 });
        let mut event = net.next(Duration::from_millis(wait));
        while let Some(e) = event {
            let now = wall_ms();
            match e {
                Event::Up { handle, node } => {
                    handles.insert(handle, node);
                    it.connected(handle, node, now);
                }
                Event::Down { handle } => {
                    handles.remove(&handle);
                    it.disconnected(handle);
                }
                Event::Message { handle, bytes } => it.message(handle, &bytes, now),
            }
            event = net.next(Duration::ZERO);
        }
        if now - told >= 30_000 {
            told = now;
            let (kb, high) = memory_kb();
            most_kb = most_kb.max(high);
            let ways = net.ways();
            hands.say(format!("# at {now} mem {kb} ways {} {} {} standing {standing} {it:?}", ways.0, ways.1, ways.2));
        }
        if now >= until {
            it.hurry();
        }
        if now >= end {
            break;
        }
    }
    let now = wall_ms();
    hands.look(&it, now);
    let (sent, received) = net.bytes();
    let ways = net.ways();
    let counts = it.counts();
    let mut out = format!(
        "name {}\nstart {start}\nuntil {until}\nbegun {begun}\nstanding {standing}\nsaved_at {saved_at}\nright {right:?}\nwrong {}\ntyped {}\nsent {sent}\nreceived {received}\nways {} {} {}\nmem_kb {most_kb}\n",
        get(args, "name"),
        hands.wrong,
        hands.typed,
        ways.0,
        ways.1,
        ways.2,
    );
    out.push_str(&format!(
        "bad {}\ndropped {}\nnot_allowed {}\nput_out {}\npassed_over {}\n",
        counts.bad, counts.dropped, counts.not_allowed, counts.put_out, counts.passed_over
    ));
    waited.sort_unstable();
    let part = |of: usize| waited.get(waited.len() * of / 100).unwrap_or(&0);
    out.push_str(&format!("waited {} {} {}\n", part(50), part(95), waited.last().unwrap_or(&0)));
    if let Some(doc) = it.document() {
        let all = elements(doc);
        let text: Vec<String> = all.iter().map(|c| c.and_then(number).map_or("|".into(), |n| n.to_string())).collect();
        out.push_str(&format!("line {}\nsaved {}\n", doc.line(), doc.is_saved()));
        let whole = format!("{:?}", doc.read());
        out.push_str(&format!("digest {}\n", azul_room_core::crypto::sha256_hex(whole.as_bytes())));
        let snapshot = doc.snapshot().map(|s| azul_room_core::crypto::sha256_hex(&s)).unwrap_or_default();
        out.push_str(&format!("snapshot {snapshot}\n"));
        let before = |caret: u64| caret.checked_sub(1).and_then(|at| all.get(at as usize)).map(|c| c.and_then(number).map_or("|".into(), |n| n.to_string()));
        if let Some(Cursor::Text { caret, .. }) = it.spot().map(|s| doc.find(s)) {
            out.push_str(&format!("caret {}\n", before(caret).unwrap_or_else(|| "0".into())));
        }
        for other in it.others() {
            if let Cursor::Text { caret, place, .. } = &other.cursor {
                if *place == body() {
                    out.push_str(&format!("other {} {}\n", other.name, before(*caret).unwrap_or_else(|| "0".into())));
                }
            }
        }
        out.push_str(&format!("kept {}\nconflicts {}\n", doc.kept().len(), doc.conflicts().len()));
        out.push_str(&format!("text {}\n", text.join(" ")));
    }
    hands.saved();
    std::fs::write(dir.join("final"), out).expect("written");
    println!("DONE");
    // Whoever asks for a last piece still gets it, then the word of this device goes.
    it.close();
    std::thread::sleep(Duration::from_secs(1));
}
