//! Honest people work, and one who is out writes over, deletes and puts back files as he likes. Whatever happens, the computers come to the same list
//! and the same chain in the end, he is out, and the owner's next act is one for everybody.

use super::*;
use crate::{
    chain::{chain_test, ChainOp},
    log::log_test::{forge_as_of, key},
    people::{people_test, PeopleOp, Rank},
    util::{hex, now},
};

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

fn files(dir: &TempDir, folder: &str) -> Vec<std::path::PathBuf> {
    let mut out: Vec<_> = std::fs::read_dir(dir.path().join(folder)).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_file()).collect();
    out.sort();
    out
}

/// Who signed what lies at each place of the log, for a storm that broke something.
fn lines_of(space: &Space, owner: &Service) -> String {
    let who = |bytes: Vec<u8>| {
        let entry = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
        let body = serde_json::from_slice::<serde_json::Value>(&crate::util::unb64("", entry["body"].as_str()?).ok()?).ok()?;
        let by = azlin_seams::DeviceId::from_bytes(crate::keys::id16("", body["by"].as_str()?).ok()?);
        let people = owner.inner.people().ok()?;
        let name = people.devices.get(&by).and_then(|device| owner.inner.name_of(&people, &device.member).ok())?;
        Some(format!("{name} after {} chain {} people {} text {}", body["prev"].as_str()?.get(..4)?, body["chain"], body["people"], body["text"].is_string()))
    };
    let all = azul_storage::ops::list_all(space.bucket.as_ref(), "l/").unwrap();
    all.iter().map(|object| format!("  {} {}\n", &object.key[43..], who(space.bucket.get(&object.key).unwrap()).unwrap_or_default())).collect()
}

fn traced(dir: &TempDir, log: &str, owner: &Service) -> String {
    let mut hash = azlin_seams::Hash32::ZERO;
    let mut out = String::new();
    for n in 1..30u64 {
        let Ok(bytes) = std::fs::read(dir.path().join(format!("{log}/{n:012}.rec"))) else { out += &format!("  TRACE {n} -\n"); if n > 14 { break } continue };
        let who = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|entry| {
            let body = serde_json::from_slice::<serde_json::Value>(&crate::util::unb64("", entry["body"].as_str()?).ok()?).ok()?;
            let by = azlin_seams::DeviceId::from_bytes(crate::keys::id16("", body["by"].as_str()?).ok()?);
            let people = owner.inner.lock();
            let name = people.devices.get(&by).and_then(|device| owner.inner.name_of(&people, &device.member).ok());
            Some(format!("{name:?} after {} chain {} people {} text {}", body["prev"].as_str()?.get(..4)?, body["chain"], body["people"], body["text"].is_string()))
        });
        out += &format!("  TRACE {n} before {} {}\n", &hex(hash.as_bytes())[..4], who.unwrap_or_default());
        hash = azlin_seams::hash32("azlin-space-kit place of a log v2", &[hash.as_bytes(), &bytes]);
    }
    out
}

fn storm(seed: u64) {
    let mut dice = Dice(seed);
    let dir = folder();
    let pcs = [Computer::new(dir.path(), "owner"), Computer::new(dir.path(), "anna"), Computer::new(dir.path(), "carl")];
    let owner = pcs[0].connect().unwrap();
    let anna = pcs[1].join(&owner.invite_member("anna").unwrap()).unwrap();
    pcs[2].join(&owner.invite_member("carl").unwrap()).unwrap();
    let ben = Computer::new(dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
    // In some of them Anna is an owner, too, and in some Ben was one.
    let rank = |is_owner: bool| if is_owner { Rank::Owner } else { Rank::Administrator };
    owner.set_rank("anna", rank(seed % 4 > 1)).unwrap();
    owner.set_rank("ben", rank(seed % 2 == 1)).unwrap();
    let space = owner.space("books", true).unwrap();
    for (name, role) in [("anna", Role::Manager), ("carl", Role::Editor), ("ben", Role::Manager)] {
        space.grant(name, role).unwrap();
    }
    for pc in &pcs {
        pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().append("first").unwrap();
    }
    let bens = ben.space("books", false).unwrap();
    bens.log("web").unwrap().append("of ben").unwrap();
    let then = space.moment().unwrap();
    let log_folder = format!("s/{}/{}", hex(space.id.as_bytes()), key(&space.log("web").unwrap(), 1).rsplit_once('/').unwrap().0);
    let people_folder = String::from("people");
    let chain_folder = format!("s/{}/c", hex(space.id.as_bytes()));
    // What Ben could sign before he was out, for the very place of his removal, and the two folders as they were.
    let people = owner.inner.people().unwrap().clone();
    let chain = space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
    let before = folder();
    copy_tree(&dir.path().join("people"), &before.path().join("people"));
    copy_tree(&dir.path().join(&chain_folder), &before.path().join(&chain_folder));
    let own = hex(ben.inner.me.member.as_bytes());
    let drive = ServiceFolder::new(dir.path());
    assert!(owner.remove_member("ben", true).unwrap().is_empty());
    if seed % 2 == 1 {
        // One owner puts the other one out: whoever sees only what Ben left there, and not that, believes Ben. So all have seen it.
        pcs.iter().for_each(|pc| drop(pc.connect().unwrap().space("books", false).unwrap().drive().unwrap()));
    }
    drop((anna, space));

    let (mut done, mut written) = (Vec::new(), Vec::new());
    for step in 0..14 {
        let (folder, first) = match dice.roll(3) {
            0 => (&people_folder, people.next),
            1 => (&chain_folder, chain.next),
            _ => (&log_folder, 4),
        };
        let all = files(&dir, folder);
        if all.len() < 2 {
            // Nothing is left of a log: nobody brings that back.
            continue;
        }
        // Any place, and mostly one of those from his removal on.
        let from = if dice.roll(4) == 0 { 0 } else { first.min(all.len() as u64 - 1) };
        let place = from + dice.roll(all.len() as u64 - from);
        // The places of a log begin with 1.
        let file = |place: u64| dir.path().join(if folder == &log_folder { format!("{folder}/{:012}.rec", place + 1) } else { format!("{folder}/{place:012}.json") });
        let at = file(place);
        let act = dice.roll(10);
        done.push((step, act, format!("{folder}/{place}")));
        if std::env::var("STORM_ONE").is_ok() { eprintln!("TRACE step {} is {:?}, before it:\n{}", step, done.last().unwrap(), traced(&dir, &log_folder, &owner)); }
        match act {
            0 => drop(std::fs::remove_file(&at)),
            1 => std::fs::write(&at, format!("rubbish {step}")).unwrap(),
            2 => (place.max(1)..all.len() as u64).for_each(|place| drop(std::fs::remove_file(file(place)))),
            3 => {
                let what = match dice.roll(3) {
                    0 => PeopleOp::RemoveMember { member: hex(owner.inner.me.member.as_bytes()) },
                    _ => PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: own.clone(), name: None, until: now() + 60, with_keys: false },
                };
                people_test::append_at(&drive, &people, &ben.inner.me.keys, now(), what);
            }
            4 => {
                let what = ChainOp::Grant { member: own.clone(), role: "manager".into() };
                chain_test::forge(&drive, &chain, &ben.inner.me.keys, people.next, what);
            }
            5 => {
                let owners = owner.space("books", false).and_then(|space| space.log("web").map(|log| forge_as_of(&log, &ben, 1, &then)));
                drop(owners);
            }
            // The honest ones start their programs and do something. What a program refuses, it refuses.
            who => {
                let pc = &pcs[(who as usize) % 3];
                let Ok(service) = pc.connect() else { continue };
                match dice.roll(5) {
                    0 => drop(service.invite_device()),
                    1 => drop(service.invite_member(&format!("guest {step}"))),
                    2 | 3 => {
                        let line = format!("line {step}");
                        if service.space("books", false).and_then(|space| space.log("web")?.append(&line)).is_ok() && pc.name != "carl" {
                            // What Carl wrote and is lost he says again only while he may write here.
                            written.push(line);
                        }
                    }
                    _ => {
                        let role = if dice.roll(2) == 0 { Role::Viewer } else { Role::Editor };
                        drop(service.space("books", false).and_then(|space| space.grant("carl", role)));
                    }
                }
            }
        }
    }
    // Everybody starts once more, and the owner does one thing. Then all agree.
    let go = |pc: &Computer| {
        let service = pc.connect()?;
        let space = service.space("books", false)?;
        space.role()?;
        let _ = space.log("web").and_then(|log| log.read(1, 100));
        Ok::<_, DriveError>(service)
    };
    // Twice: one can only say again what it had said when the others have taken away what they left.
    let all_start = || pcs.iter().chain(&pcs).for_each(|pc| {
        if std::env::var("STORM_ONE").is_ok() { eprintln!("TRACE start {}, before it:\n{}", pc.name, traced(&dir, &log_folder, &owner)); }
        if let Err(e) = go(pc) { eprintln!("TRACE {e}") }
    });
    all_start();
    let mut deleted = 0;
    let owner = loop {
        let owner = go(&pcs[0]).unwrap_or_else(|e| panic!("seed {seed}: {e} after {done:?}"));
        match owner.invite_member("the last one").map(|_| ()) {
            Ok(()) => break owner,
            // Ben was an owner, and put the owner out who put him out. The message says what to do: delete the file.
            Err(e) if e.to_string().contains("delete the file") && seed % 2 == 1 && deleted < 9 => {
                let file = e.to_string().split('"').nth(1).unwrap().to_string();
                std::fs::remove_file(dir.path().join(file)).unwrap();
                deleted += 1;
                all_start();
            }
            Err(e) => panic!("seed {seed}: {e} after {done:?}"),
        }
    };
    owner.space("books", false).unwrap().grant("carl", Role::Editor).unwrap_or_else(|e| panic!("seed {seed}: {e} after {done:?}"));
    let web = owner.space("books", false).unwrap();
    web.log("web").and_then(|log| log.append("last")).unwrap_or_else(|e| panic!("seed {seed}: {e} after {done:?}\n{}", lines_of(&web, &owner)));
    // Whoever had said something else there says it again behind that.
    all_start();
    let seen: Vec<_> = pcs
        .iter()
        .chain([&Computer::new(dir.path(), "new")])
        .map(|pc| {
            let service = if pc.name == "new" { pc.join(&owner.invite_device().unwrap()) } else { pc.connect() };
            let service = service.unwrap_or_else(|e| panic!("seed {seed}, {}: {e} after {done:?}", pc.name));
            let space = service.space("books", false).unwrap_or_else(|e| panic!("seed {seed}, {}: {e} after {done:?}", pc.name));
            let names: Vec<_> = service.members().unwrap().into_iter().map(|member| (member.name, member.rank)).collect();
            assert!(names.iter().all(|(name, _)| name != "ben"), "seed {seed}, {}: {names:?} after {done:?}", pc.name);
            let lines = space.log("web").and_then(|log| log.read(1, 100)).unwrap_or_else(|e| panic!("seed {seed}, {}: {e} after {done:?}", pc.name));
            let lines: Vec<_> = lines.into_iter().map(|line| (line.number, line.by, line.text)).collect();
            assert!(lines.iter().all(|(_, _, text)| text != "hostile"), "seed {seed}, {}: {lines:?} after {done:?}", pc.name);
            assert!(lines.iter().any(|(_, _, text)| text == "last"), "seed {seed}, {}: {lines:?} after {done:?}", pc.name);
            for line in &written {
                assert!(lines.iter().any(|(_, _, text)| text == line), "seed {seed}, {}: {line} is lost, {lines:?} after {done:?}", pc.name);
            }
            (names, space.members().unwrap(), space.with_chain(|chain, _| Ok(chain.head)).unwrap(), lines)
        })
        .collect();
    assert!(seen.windows(2).all(|two| two[0] == two[1]), "seed {seed}: {seen:?} after {done:?}");
    assert!(ben.members().is_err(), "seed {seed}");
}

/// `STORMS` says how many: 1,000 of them went through on 22 December 2026.
#[test]
fn whatever_somebody_does_who_is_out_the_others_agree_and_he_stays_out() {
    let seeds = std::env::var("STORMS").ok().and_then(|n| n.parse().ok()).unwrap_or(6);
    if let Some(one) = std::env::var("STORM_ONE").ok().and_then(|n| n.parse().ok()) { return storm(one); }
    let next = std::sync::atomic::AtomicU64::new(1);
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if seed > seeds {
                    break;
                }
                storm(seed);
            });
        }
    });
}
