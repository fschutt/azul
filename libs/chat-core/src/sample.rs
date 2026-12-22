//! The people and the conversations the scenes and `--sample` show: made up, the same every time. Three teams with text and voice
//! channels, direct messages, a group, a message request, threads, reactions, an edit, a delete, a call, a picture, a voice message,
//! a file, a mention. The faces and the picture are drawn for it (`sample/`).

use std::collections::BTreeMap;

use azul_room_core::entry::{place, Attachment, Entry, Kind};

use crate::log::{Log, Marker};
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
        e.files = vec![Attachment { name: name.to_string(), size, link: link.to_string(), ..Attachment::default() }];
        self.put(who, minutes, e)
    }
}

fn person(device: &str, name: &str) -> Person {
    Person { device: device.to_string(), name: name.to_string() }
}

/// The pictures of the sample's people, by device id: drawn for it.
pub fn face(device: &str) -> Option<&'static [u8]> {
    Some(match device {
        "dev-anna" => include_bytes!("../sample/anna.jpg"),
        "dev-bernd" => include_bytes!("../sample/bernd.jpg"),
        "dev-chiara" => include_bytes!("../sample/chiara.jpg"),
        "dev-dmitri" => include_bytes!("../sample/dmitri.jpg"),
        "dev-elif" => include_bytes!("../sample/elif.jpg"),
        "dev-jonas" => include_bytes!("../sample/jonas.jpg"),
        "dev-noor" => include_bytes!("../sample/noor.jpg"),
        "dev-pavel" => include_bytes!("../sample/pavel.jpg"),
        ME => include_bytes!("../sample/me.jpg"),
        _ => return None,
    })
}

/// The bytes of a file the sample's messages carry, by its name.
pub fn file(name: &str) -> Option<&'static [u8]> {
    (name == "harbour.jpg").then_some(include_bytes!("../sample/harbour.jpg"))
}

/// The people of the sample who are here now, this device's own among them.
pub const ONLINE: [&str; 6] = [ME, "dev-anna", "dev-bernd", "dev-chiara", "dev-elif", "dev-noor"];

/// Who is in the sample's voice channels: the channel's room and the person.
pub fn in_voice() -> Vec<(String, &'static str)> {
    vec![(room_id(31), "dev-chiara"), (room_id(31), "dev-elif"), (room_id(31), "dev-noor")]
}

/// The loudness of the sample's voice message.
const WAVE: &str = "bcegknrtvspmjgdcbacfjotwyxuqmhebbdhlqvyxsnjfcbbdgkpsurnjfcba";

/// What the sample is built into.
#[derive(Default)]
struct Built {
    index: Index,
    records: BTreeMap<String, Vec<Record>>,
}

impl Built {
    /// Adds conversation `n` with what `w` wrote; the last `new` messages of others are unread.
    fn add(&mut self, n: u32, kind: SpaceKind, title: &str, people: &[Person], w: Writer, new: usize) {
        let id = room_id(n);
        let mut space = Space::new(&id, kind, title);
        space.people = people.to_vec();
        space.link = format!("azlin://chat/{id}#{}", room_id(900 + n));
        space.active = w.records.last().map_or(0, |r| r.entry.ts);
        let msgs: Vec<&Record> = w.records.iter().filter(|r| r.entry.kind == Kind::Msg).collect();
        let others: Vec<usize> = msgs.iter().enumerate().filter(|(_, r)| r.sender != ME).map(|(i, _)| i).collect();
        let first_unread = if new == 0 { msgs.len() } else { others.iter().rev().nth(new - 1).copied().unwrap_or(0) };
        space.read = match first_unread {
            0 => Marker::default(),
            n => Marker { ts: msgs[n - 1].entry.ts, id: msgs[n - 1].id.clone() },
        };
        self.index.put(space);
        self.records.insert(id, w.records);
    }

    /// Conversation `n` with a few lines, each `(who, minutes after the one before, text)`.
    fn talk(&mut self, n: u32, title: &str, people: &[Person], start: u64, lines: &[(&str, u64, &str)], new: usize) {
        let mut w = Writer::new(people, n, start);
        for (who, minutes, text) in lines {
            w.say(who, *minutes, text);
        }
        self.add(n, SpaceKind::Channel, title, people, w, new);
    }

    /// Makes conversation `home` the home of team `name` with the text channels `text` and the voice channels `voice`.
    fn team(&mut self, home: u32, name: &str, text: &[(u32, &str, &str)], voice: &[(u32, &str)]) {
        let mut entries = vec![Entry::place(place::TEAM, name, "", None, true, 0)];
        for (n, title, topic) in text {
            if *n == home {
                entries.push(Entry::place(place::TOPIC, title, topic, None, true, 0));
            } else {
                let link = format!("azlin://chat/{}#{}", room_id(*n), room_id(900 + n));
                entries.push(Entry::place(place::TEXT, title, "", Some(&link), true, 0));
            }
        }
        for (n, title) in voice {
            let link = format!("azlin://meet/{}#{}", room_id(*n), room_id(900 + n));
            entries.push(Entry::place(place::VOICE, title, "", Some(&link), true, 0));
        }
        let id = room_id(home);
        let mut log = Log::new();
        let list = self.records.entry(id.clone()).or_default();
        for (i, mut entry) in entries.into_iter().enumerate() {
            entry.ts = 1 + i as u64;
            let record = Record { id: format!("s{home}t{i:03}"), sender: "dev-anna".to_string(), entry };
            log.apply(&record);
            list.insert(i, record);
        }
        // they came with the team: a conversation that was here before it would stay outside
        for (n, _, _) in text {
            if let Some(sp) = self.index.find_mut(&room_id(*n)) {
                sp.team.clone_from(&id);
            }
        }
        self.index.take_places(&id, log.places());
        for (n, _, topic) in text {
            if let Some(sp) = self.index.find_mut(&room_id(*n)) {
                sp.topic = (*topic).to_string();
            }
        }
    }
}

/// The sample as of `now_ms` (the newest message is a few minutes old).
#[allow(clippy::too_many_lines)] // the text of the sample
pub fn sample(now_ms: u64) -> Sample {
    let me = person(ME, "Felix");
    let anna = person("dev-anna", "Anna");
    let bernd = person("dev-bernd", "Bernd");
    let chiara = person("dev-chiara", "Chiara");
    let dmitri = person("dev-dmitri", "Dmitri");
    let elif = person("dev-elif", "Elif");
    let jonas = person("dev-jonas", "Jonas");
    let noor = person("dev-noor", "Noor");
    let pavel = person("dev-pavel", "Pavel");
    let stranger = person("dev-stranger", "Mika");
    let team = vec![me.clone(), anna.clone(), bernd.clone(), chiara.clone(), dmitri.clone(), elif, jonas.clone(), noor.clone(), pavel];
    let people: Vec<Person> = team.iter().cloned().chain([stranger.clone()]).collect();
    let mut b = Built::default();
    let hour = 60 * MIN;
    let day = 24 * hour;

    // #general: the team's home, with a thread, reactions, a picture, a voice message, an edit, a delete, a call, a file, a mention
    let mut w = Writer::new(&people, 1, now_ms.saturating_sub(day + 2 * hour));
    let first = w.say("dev-anna", 0, "Good morning. The release branch is cut, builds are running.");
    for who in ["dev-bernd", "dev-chiara", ME] {
        w.react(who, &first, "thumb");
    }
    w.react("dev-noor", &first, "party");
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
    // today
    w.t = now_ms.saturating_sub(98 * MIN);
    w.put("dev-bernd", 0, Entry::call("azlin://meet/00000000000000000000000001#00000000000000000000000002", 0));
    w.say("dev-bernd", 1, "Starting a quick call about the release notes, join if you can.");
    let picture = w.file("dev-elif", 20, "The new start picture, straight from the harbour", "harbour.jpg", 16_490, "");
    for who in ["dev-anna", "dev-noor", "dev-chiara", ME] {
        w.react(who, &picture, "heart");
    }
    for who in ["dev-bernd", "dev-dmitri"] {
        w.react(who, &picture, "fire");
    }
    let mut quoting = Entry::message("That is lovely. Can we use it for the login page too?", None, 0);
    quoting.re = Some(picture.clone());
    w.put(ME, 4, quoting);
    let mut voice = Entry::message("", None, 0);
    voice.files = vec![Attachment { name: "voice.wav".to_string(), size: 61_000, ms: 42_000, wave: WAVE.to_string(), ..Attachment::default() }];
    w.put("dev-noor", 21, voice);
    let m = w.mention("dev-anna", 18, "@Felix can you review the sizes before lunch?", &[ME]);
    w.react("dev-chiara", &m, "eyes");
    let last = w.say("dev-chiara", 16, "I can take the second half.");
    w.react("dev-anna", &last, "thumb");
    w.put("dev-anna", 0, Entry::pin(&typo, true, 0));
    b.add(1, SpaceKind::Channel, "general", &team, w, 2);

    // #design
    let mut w = Writer::new(&people, 2, now_ms.saturating_sub(2 * day));
    w.say("dev-chiara", 0, "New icons are in the drive: Design/Icons/v4.");
    w.say("dev-anna", 8, "They look good. The rail needs the 18 dp version.");
    let q = w.say("dev-chiara", 20, "Which one do we use for the Call button?");
    w.reply("dev-anna", 3, &q, "The filled handset, like in AzMeet.");
    b.add(2, SpaceKind::Channel, "design", &team, w, 0);

    b.talk(3, "releases", &team, now_ms.saturating_sub(5 * day), &[
        ("dev-bernd", 0, "0.9.4 is out. Notes are in the usual place."),
        ("dev-anna", 5, "Thanks. Mirrors are updating."),
    ], 0);
    b.talk(4, "random", &team, now_ms.saturating_sub(3 * hour), &[
        ("dev-dmitri", 0, "Lunch at the market today?"),
        ("dev-jonas", 4, "Yes please."),
        ("dev-noor", 3, "In. The dumpling stand is back"),
    ], 2);

    // two more teams
    let kites = vec![me.clone(), jonas.clone(), noor.clone(), dmitri.clone()];
    b.talk(11, "weekend", &kites, now_ms.saturating_sub(5 * hour), &[
        ("dev-jonas", 0, "Wind looks right for Sunday, 4 to 5 from the west."),
        ("dev-noor", 9, "I can bring the big one."),
        ("dev-dmitri", 12, "Count me in."),
        ("dev-jonas", 2, "Meet at the dyke at ten."),
    ], 4);
    b.talk(12, "gear", &kites, now_ms.saturating_sub(6 * day), &[("dev-noor", 0, "The new lines arrived.")], 0);
    let readers = vec![me.clone(), anna.clone(), chiara.clone()];
    b.talk(21, "now-reading", &readers, now_ms.saturating_sub(2 * day), &[
        ("dev-anna", 0, "Chapter nine until Thursday?"),
        ("dev-chiara", 40, "Fine with me."),
    ], 0);
    b.team(1, "Harbour Studio", &[
        (1, "general", "Everything about the release"),
        (2, "design", "Icons, colours, pictures"),
        (3, "releases", ""),
        (4, "random", ""),
    ], &[(30, "Stand-up"), (31, "Lounge")]);
    b.team(11, "Kite Club", &[(11, "weekend", "Where the wind is"), (12, "gear", "")], &[(32, "At the dyke")]);
    b.team(21, "Book Night", &[(21, "now-reading", "")], &[]);

    // direct messages: one with unread answers, one read, a group without a name
    let pair = vec![me.clone(), anna];
    let mut w = Writer::new(&pair, 5, now_ms.saturating_sub(3 * hour));
    w.say(ME, 0, "Did you see the size report?");
    w.say("dev-anna", 6, "Yes. Two files are bigger than last week.");
    w.say("dev-anna", 1, "I can look at them with you after lunch.");
    b.add(5, SpaceKind::Direct, "", &pair, w, 2);
    let pair = vec![me.clone(), bernd];
    let mut w = Writer::new(&pair, 6, now_ms.saturating_sub(4 * day));
    w.say("dev-bernd", 0, "The Android build is green now.");
    w.say(ME, 10, "Great, thank you.");
    b.add(6, SpaceKind::Direct, "", &pair, w, 0);
    let trio = vec![me.clone(), chiara, dmitri];
    let mut w = Writer::new(&trio, 7, now_ms.saturating_sub(6 * hour));
    w.say("dev-chiara", 0, "Planning the offsite: Thursday or Friday?");
    w.say("dev-dmitri", 7, "Friday works for me.");
    b.add(7, SpaceKind::Group, "", &trio, w, 0);

    // a message request from someone this device does not know
    let pair = vec![me.clone(), stranger];
    let mut w = Writer::new(&pair, 8, now_ms.saturating_sub(30 * MIN));
    w.say("dev-stranger", 0, "Hi, I got your link from the forum. Could I ask about the beta?");
    b.add(8, SpaceKind::Direct, "", &pair, w, 1);
    if let Some(s) = b.index.find_mut(&room_id(8)) {
        s.state = SpaceState::Request;
    }
    if let Some(s) = b.index.find_mut(&room_id(3)) {
        s.muted = true;
    }
    Sample { me, people, index: b.index, records: b.records }
}

#[cfg(test)]
#[path = "sample_test.rs"]
mod sample_test;
