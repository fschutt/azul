//! The people and the conversations the scenes and `--sample` show: made up, the same every time. A team of five with
//! channels, direct messages, a group, a message request, threads, reactions, an edit, a delete, a call, files, a mention.

use std::collections::BTreeMap;

use azul_room_core::entry::{Attachment, Entry, Kind};

use crate::log::Marker;
use crate::record::Record;
use crate::space::{Index, Person, Space, SpaceKind, SpaceState};

/// This device's id in the sample.
pub const ME: &str = "dev-me";

/// What a sample holds.
pub struct Sample {
    pub me: Person,
    pub people: Vec<Person>,
    pub index: Index,
    pub records: BTreeMap<String, Vec<Record>>,
}

/// The room id of sample space `n`: 26 characters of the id alphabet.
pub fn room_id(n: u32) -> String {
    format!("{n:0>26}")
}

const MIN: u64 = 60_000;

struct Writer {
    people: Vec<Person>,
    records: Vec<Record>,
    t: u64,
    n: u32,
    room: u32,
}

impl Writer {
    fn new(people: &[Person], room: u32, start: u64) -> Writer {
        Writer { people: people.to_vec(), records: Vec::new(), t: start, n: 0, room }
    }

    fn name_of(&self, who: &str) -> String {
        self.people.iter().find(|p| p.device == who).map(|p| p.name.clone()).unwrap_or_default()
    }

    /// Writes `entry` by `who`, `minutes` after the one before; its id.
    fn put(&mut self, who: &str, minutes: u64, mut entry: Entry) -> String {
        self.t += minutes * MIN;
        self.n += 1;
        entry.ts = self.t;
        entry.name = self.name_of(who);
        let id = format!("s{}m{:03}", self.room, self.n);
        self.records.push(Record { id: id.clone(), sender: who.to_string(), entry });
        id
    }

    fn say(&mut self, who: &str, minutes: u64, text: &str) -> String {
        self.put(who, minutes, Entry::message(text, None, 0))
    }

    fn reply(&mut self, who: &str, minutes: u64, to: &str, text: &str) -> String {
        self.put(who, minutes, Entry::message(text, Some(to), 0))
    }

    fn mention(&mut self, who: &str, minutes: u64, text: &str, mentions: &[&str]) -> String {
        let mut e = Entry::message(text, None, 0);
        e.mentions = mentions.iter().map(|m| m.to_string()).collect();
        self.put(who, minutes, e)
    }

    fn react(&mut self, who: &str, to: &str, reaction: &str) {
        self.put(who, 0, Entry::react(to, reaction, true, 0));
    }

    fn file(&mut self, who: &str, minutes: u64, text: &str, name: &str, size: u64, link: &str) -> String {
        let mut e = Entry::message(text, None, 0);
        e.files = vec![Attachment { name: name.to_string(), size, link: link.to_string(), data: String::new() }];
        self.put(who, minutes, e)
    }
}

fn person(device: &str, name: &str) -> Person {
    Person { device: device.to_string(), name: name.to_string() }
}

/// The sample as of `now_ms` (the newest message is a few minutes old).
pub fn sample(now_ms: u64) -> Sample {
    let me = person(ME, "You");
    let anna = person("dev-anna", "Anna");
    let bernd = person("dev-bernd", "Bernd");
    let chiara = person("dev-chiara", "Chiara");
    let dmitri = person("dev-dmitri", "Dmitri");
    let stranger = person("dev-stranger", "Mika");
    let people = vec![me.clone(), anna.clone(), bernd.clone(), chiara.clone(), dmitri.clone(), stranger.clone()];
    let team = vec![me.clone(), anna.clone(), bernd.clone(), chiara.clone(), dmitri.clone()];
    let mut index = Index::default();
    let mut records: BTreeMap<String, Vec<Record>> = BTreeMap::new();
    let day = 24 * 60 * MIN;
    let mut add = |index: &mut Index, n: u32, kind: SpaceKind, title: &str, people: &[Person], w: Writer, read_back: usize, state: SpaceState| {
        let id = room_id(n);
        let mut space = Space::new(&id, kind, title);
        space.people = people.to_vec();
        space.state = state;
        space.link = format!("azlin://chat/{id}#{}", room_id(900 + n));
        space.active = w.records.last().map_or(0, |r| r.entry.ts);
        // everything before the last `read_back` messages of others is read
        let msgs: Vec<&Record> = w.records.iter().filter(|r| r.entry.kind == Kind::Msg).collect();
        let mut first_unread = msgs.len();
        let mut seen = 0;
        for (i, r) in msgs.iter().enumerate().rev() {
            if read_back > 0 && r.sender != ME {
                seen += 1;
                if seen == read_back {
                    first_unread = i;
                    break;
                }
            }
        }
        space.read = match first_unread {
            0 => Marker::default(),
            n => Marker { ts: msgs[n - 1].entry.ts, id: msgs[n - 1].id.clone() },
        };
        index.put(space);
        records.insert(id, w.records);
    };

    // #general: the team's room, with a thread, reactions, an edit, a delete, a call, a file, a mention
    let mut w = Writer::new(&people, 1, now_ms.saturating_sub(day));
    let first = w.say("dev-anna", 0, "Good morning. The release branch is cut, builds are running.");
    w.react("dev-bernd", &first, "thumb");
    w.react("dev-chiara", &first, "thumb");
    w.react(ME, &first, "thumb");
    w.say("dev-bernd", 3, "Thanks Anna. I will check the Android build once it is green.");
    let q = w.say("dev-chiara", 12, "Does anyone know why the phone preview crops the bottom bar?");
    w.reply("dev-dmitri", 2, &q, "It is the inset: the gesture bar takes 24 dp on the Pixel.");
    w.reply("dev-chiara", 1, &q, "That explains it, thank you.");
    w.reply(ME, 4, &q, "I will add the inset to the frame today.");
    let typo = w.say("dev-anna", 30, "The standup is at 10:00 in the large room.");
    w.put("dev-anna", 1, Entry::edit(&typo, "The standup is at 10:30 in the large room.", 0));
    let oops = w.say("dev-bernd", 5, "Wrong channel, sorry.");
    w.put("dev-bernd", 1, Entry::delete(&oops, 0));
    w.file("dev-dmitri", 20, "Here are the numbers for the quarter.", "quarter-numbers.pdf", 482_113, "Team/Reports/quarter-numbers.pdf");
    let m = w.mention("dev-anna", 14, "@You can you review the sizes before lunch?", &[ME]);
    w.react("dev-chiara", &m, "eyes");
    w.put("dev-bernd", 9, Entry::call("azlin://meet/00000000000000000000000001#00000000000000000000000002", 0));
    w.say("dev-bernd", 1, "Starting a quick call about the release notes, join if you can.");
    let last = w.say("dev-chiara", 6, "Joining in a minute.");
    w.react("dev-anna", &last, "heart");
    add(&mut index, 1, SpaceKind::Channel, "general", &team, w, 3, SpaceState::Active);

    // #design
    let mut w = Writer::new(&people, 2, now_ms.saturating_sub(2 * day));
    w.say("dev-chiara", 0, "New icons are in the drive: Design/Icons/v4.");
    w.say("dev-anna", 8, "They look good. The rail needs the 18 dp version.");
    let q = w.say("dev-chiara", 20, "Which one do we use for the Call button?");
    w.reply("dev-anna", 3, &q, "The filled handset, like in AzMeet.");
    add(&mut index, 2, SpaceKind::Channel, "design", &team, w, 0, SpaceState::Active);

    // #releases (muted, long quiet)
    let mut w = Writer::new(&people, 3, now_ms.saturating_sub(5 * day));
    w.say("dev-bernd", 0, "0.9.4 is out. Notes are in the usual place.");
    w.say("dev-anna", 5, "Thanks. Mirrors are updating.");
    add(&mut index, 3, SpaceKind::Channel, "releases", &team, w, 0, SpaceState::Active);
    if let Some(s) = index.find_mut(&room_id(3)) {
        s.muted = true;
    }

    // #random
    let mut w = Writer::new(&people, 4, now_ms.saturating_sub(3 * day));
    w.say("dev-dmitri", 0, "Lunch at the market on Friday?");
    w.say("dev-chiara", 4, "Yes please.");
    add(&mut index, 4, SpaceKind::Channel, "random", &team, w, 0, SpaceState::Active);

    // a direct message with unread answers
    let pair = vec![me.clone(), anna.clone()];
    let mut w = Writer::new(&pair, 5, now_ms.saturating_sub(3 * 60 * MIN));
    w.say(ME, 0, "Did you see the size report?");
    w.say("dev-anna", 6, "Yes. Two files are bigger than last week.");
    w.say("dev-anna", 1, "I can look at them with you after lunch.");
    add(&mut index, 5, SpaceKind::Direct, "", &pair, w, 2, SpaceState::Active);

    // a direct message, read
    let pair = vec![me.clone(), bernd.clone()];
    let mut w = Writer::new(&pair, 6, now_ms.saturating_sub(4 * day));
    w.say("dev-bernd", 0, "The Android build is green now.");
    w.say(ME, 10, "Great, thank you.");
    add(&mut index, 6, SpaceKind::Direct, "", &pair, w, 0, SpaceState::Active);

    // a group without a name
    let trio = vec![me.clone(), chiara.clone(), dmitri.clone()];
    let mut w = Writer::new(&trio, 7, now_ms.saturating_sub(6 * 60 * MIN));
    w.say("dev-chiara", 0, "Planning the offsite: Thursday or Friday?");
    w.say("dev-dmitri", 7, "Friday works for me.");
    add(&mut index, 7, SpaceKind::Group, "", &trio, w, 0, SpaceState::Active);

    // a message request from someone this device does not know
    let pair = vec![me.clone(), stranger.clone()];
    let mut w = Writer::new(&pair, 8, now_ms.saturating_sub(30 * MIN));
    w.say("dev-stranger", 0, "Hi, I got your link from the forum. Could I ask about the beta?");
    add(&mut index, 8, SpaceKind::Direct, "", &pair, w, 1, SpaceState::Request);

    Sample { me, people, index, records }
}

#[cfg(test)]
#[path = "sample_test.rs"]
mod sample_test;
