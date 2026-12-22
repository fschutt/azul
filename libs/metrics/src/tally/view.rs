//! The rows of a graph: one for each hour or day, for all servers together and for each one.
//!
//! **A gap is a gap.** An hour in which no server counted has no row, and a server that was off has none for itself. A server that was on
//! and had no visitors has a row with zeros: it counted the seconds it was on ([`super::count::UP_SECONDS`]).
//!
//! Servers that do not have each other's numbers give a view each, and [`View::joined`] makes one of them. The times stay exact, because a row
//! carries its histograms, and so do the names, because each server has its list. Visitors are the sum of the servers then: sketches stay on the
//! servers.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::{
    book::Book,
    cell::{day_of, ServerId, Span},
    count::{is_greatest, Id, MOST, UP_SECONDS},
    fold::Total,
    hist::{Hist, BANDS},
    shelf::date_of,
    top::{Best, TopSum},
};

/// The most rows of a view: 90 days of hours, or five years of days.
pub const ROWS: usize = 2_400;
/// The most servers that are shown apart; the others are in the sum.
pub const LINES: usize = 64;
/// The most names of a list, for all servers together and for one.
pub const NAMES: usize = 200;
pub const NAMES_OF_ONE: usize = 100;
/// A view that has all servers may be this many seconds behind what one of them says of itself: the servers hand each other their numbers
/// every few minutes.
const BEHIND: u64 = 900;

/// What a view shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The first hour, and the one after the last.
    pub from: u32,
    pub to: u32,
    pub step: Span,
    /// Only this subject; `None` for all of them.
    pub subject: Option<String>,
}

impl Ask {
    /// The last `days` days with today, which is not over yet: in hours up to three days, in days from there on. `now` is the hour.
    #[must_use]
    pub fn last(days: u32, now: u32) -> Ask {
        let step = if days <= 3 { Span::Hour } else { Span::Day };
        let from = day_of(now).saturating_sub(days.saturating_sub(1).saturating_mul(24));
        let to = if step == Span::Hour { now.saturating_add(1) } else { day_of(now).saturating_add(24) };
        Ask { from, to, step, subject: None }
    }
}

/// The numbers of one step, or of the whole time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// How many servers counted.
    pub servers: u32,
    pub counts: BTreeMap<Id, u64>,
    pub hists: BTreeMap<u8, Hist>,
    /// For each histogram the median and the 95 %, in microseconds.
    pub times: BTreeMap<u8, [u64; 2]>,
    /// For each kind of visitors about how many there were. Over several days it is the sum of the days.
    pub crowds: BTreeMap<u8, u64>,
}

impl Row {
    fn of(total: &Total, servers: usize) -> Row {
        let crowds = total.crowds().collect::<Vec<_>>().into_iter().filter_map(|kind| Some((kind, total.crowd(kind)?))).collect();
        Row { servers: u32::try_from(servers).unwrap_or(u32::MAX), counts: total.counts.clone(), hists: total.hists.clone(), times: BTreeMap::new(), crowds }.timed()
    }

    /// Caps the sums, so that they can be written ([`MOST`]), and reads the times from the histograms.
    fn timed(mut self) -> Row {
        let bands = self.hists.values_mut().flat_map(|hist| hist.0.iter_mut());
        for value in self.counts.values_mut().chain(self.crowds.values_mut()).chain(bands) {
            *value = (*value).min(MOST);
        }
        self.hists.retain(|_, hist| !hist.is_empty());
        self.times = self.hists.iter().filter_map(|(id, hist)| Some((*id, [hist.at(50)?, hist.at(95)?]))).collect();
        self
    }

    /// Adds the row of another server.
    fn add(&mut self, other: &Row) {
        self.servers = self.servers.saturating_add(other.servers);
        for (id, value) in &other.counts {
            let slot = self.counts.entry(*id).or_insert(0);
            *slot = if is_greatest(*id) { (*slot).max(*value) } else { slot.saturating_add(*value) };
        }
        for (id, hist) in &other.hists {
            self.hists.entry(*id).or_default().add(hist);
        }
        for (kind, people) in &other.crowds {
            let slot = self.crowds.entry(*kind).or_insert(0);
            *slot = slot.saturating_add(*people);
        }
    }

    #[must_use]
    pub fn get(&self, id: Id) -> u64 {
        self.counts.get(&id).copied().unwrap_or(0)
    }

    fn to_json(&self) -> Value {
        let map = |pairs: Vec<(String, Value)>| Value::Object(pairs.into_iter().collect::<Map<_, _>>());
        json!({
            "s": self.servers,
            "c": map(self.counts.iter().map(|(id, value)| (id.to_string(), json!(value))).collect()),
            "h": map(self.hists.iter().map(|(id, hist)| (id.to_string(), hist.0.iter().enumerate().filter(|(_, count)| **count > 0).flat_map(|(band, count)| [json!(band), json!(count)]).collect())).collect()),
            "v": map(self.crowds.iter().map(|(id, value)| (id.to_string(), json!(value))).collect()),
        })
    }

    fn of_json(value: &Value) -> Option<Row> {
        fn pairs<K: std::str::FromStr + Ord, V>(value: &Value, read: impl Fn(&Value) -> Option<V>) -> Option<BTreeMap<K, V>> {
            value.as_object()?.iter().take(super::cell::COUNTS).map(|(key, value)| Some((key.parse().ok()?, read(value)?))).collect()
        }
        let small = |value: &Value| value.as_u64().filter(|value| *value <= MOST);
        let hist = |value: &Value| {
            let mut out = Hist::default();
            for two in value.as_array()?.chunks(2).take(BANDS) {
                *out.0.get_mut(usize::try_from(two.first()?.as_u64()?).ok()?)? = small(two.get(1)?)?;
            }
            Some(out)
        };
        let row = Row { servers: u32::try_from(value["s"].as_u64()?).ok()?, counts: pairs(&value["c"], small)?, hists: pairs(&value["h"], hist)?, times: BTreeMap::new(), crowds: pairs(&value["v"], small)? };
        Some(row.timed())
    }
}

/// The rows of one server, or of all together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    /// `None` for all servers.
    pub server: Option<ServerId>,
    pub name: String,
    /// One for each step; `None` where nobody counted. Empty when they were left out ([`View::shorter`]).
    pub rows: Vec<Option<Row>>,
    pub total: Row,
    /// The most frequent names of this server; those of all together are in [`View::names`].
    pub names: BTreeMap<u8, Names>,
}

/// The most frequent names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    /// How often any name came, also the ones that are not listed.
    pub seen: u64,
    /// A name that is not listed came at most this often, or too few people asked for it.
    pub floor: u64,
    pub best: Vec<Best>,
}

impl Names {
    fn of(tops: &BTreeMap<u8, TopSum>, most: usize) -> BTreeMap<u8, Names> {
        tops.iter().map(|(id, sum)| (*id, Names { seen: sum.seen(), floor: sum.floor(most), best: sum.best(most) })).collect()
    }

    /// The lists of several servers as one.
    fn joined(lists: &[&Names]) -> Names {
        let mut found: BTreeMap<&str, Best> = BTreeMap::new();
        let floor = lists.iter().fold(0, |sum: u64, list| sum.saturating_add(list.floor));
        for best in lists.iter().flat_map(|list| &list.best) {
            let slot = found.entry(best.name.as_str()).or_insert_with(|| Best { name: best.name.clone(), count: 0, over: 0, missed: 0 });
            slot.count = slot.count.saturating_add(best.count);
            slot.over = slot.over.saturating_add(best.over);
        }
        for (name, slot) in &mut found {
            // What a list that has the name says it missed, and for one that does not have it all that may be hidden there.
            slot.missed = lists.iter().map(|list| list.best.iter().find(|best| best.name == *name).map_or(list.floor, |best| best.missed)).fold(0, u64::saturating_add);
        }
        let mut best: Vec<Best> = found.into_values().collect();
        best.sort_by(|a, b| b.surely().cmp(&a.surely()).then_with(|| b.count.cmp(&a.count)).then_with(|| a.name.cmp(&b.name)));
        let cut = best.iter().skip(NAMES).map(Best::at_most).max().unwrap_or(0);
        best.truncate(NAMES);
        Names { seen: lists.iter().fold(0, |sum, list| sum.saturating_add(list.seen)), floor: floor.max(cut), best }
    }
}

/// A graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub from: u32,
    pub to: u32,
    pub step: Span,
    /// All servers together.
    pub all: Line,
    /// Each server, by its name.
    pub each: Vec<Line>,
    pub names: BTreeMap<u8, Names>,
    /// The servers that were asked and did not answer: what they counted is not in it.
    pub missed: Vec<String>,
}

/// A column of a CSV file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Count(Id),
    /// A time in milliseconds: the median (0) or the 95 % (1).
    Time(u8, usize),
    Crowd(u8),
}

#[derive(Default)]
struct Building {
    steps: BTreeMap<usize, (Total, std::collections::BTreeSet<ServerId>)>,
    /// The visitors and the lists of the whole time: days have them, hours do not.
    days: Total,
    sum: Total,
}

impl View {
    /// The view of the cells of a book. The visitors and the lists of names come from the days, the rows from the hours or the days.
    #[must_use]
    pub fn of(book: &Book, ask: &Ask) -> View {
        let width = ask.step.hours();
        let from = ask.from - ask.from % width;
        let steps = (ask.to.saturating_sub(from).div_ceil(width) as usize).min(ROWS);
        let to = from.saturating_add(u32::try_from(steps).unwrap_or(0).saturating_mul(width));
        let mut all = Building::default();
        let mut each: BTreeMap<ServerId, Building> = BTreeMap::new();
        for (key, entry) in &book.cells {
            if ask.subject.as_ref().is_some_and(|subject| *subject != key.subject) || key.start.saturating_add(key.span.hours()) <= from || key.start >= to {
                continue;
            }
            let own = each.entry(key.server).or_default();
            for building in [&mut all, own] {
                if key.span == ask.step {
                    let step = building.steps.entry(((key.start.max(from) - from) / width) as usize).or_default();
                    step.0.add(&entry.cell);
                    step.1.insert(key.server);
                    building.sum.add(&entry.cell);
                }
                if key.span == Span::Day && ask.step == Span::Hour {
                    building.days.add(&entry.cell);
                }
            }
        }
        let mut names = BTreeMap::new();
        let mut line = |server: Option<ServerId>, building: Building| {
            let mut rows: Vec<Option<Row>> = vec![None; steps];
            let mut servers = 0;
            for (at, (total, counted)) in &building.steps {
                if let Some(slot) = rows.get_mut(*at) {
                    *slot = Some(Row::of(total, counted.len()));
                }
                servers = servers.max(counted.len());
            }
            let mut total = Row::of(&building.sum, servers);
            let whole = if ask.step == Span::Hour { &building.days } else { &building.sum };
            total.crowds = Row::of(whole, 0).crowds;
            let mut own = BTreeMap::new();
            if server.is_none() {
                names = Names::of(&whole.tops, NAMES);
            } else {
                own = Names::of(&whole.tops, NAMES_OF_ONE);
            }
            let name = server.map(|id| book.servers.get(&id).map_or_else(|| id.text(), |name| name.name.clone())).unwrap_or_default();
            Line { server, name, rows, total, names: own }
        };
        let all = line(None, all);
        let mut each: Vec<Line> = each.into_iter().map(|(id, building)| line(Some(id), building)).collect();
        each.sort_by(|a, b| a.name.cmp(&b.name).then(a.server.cmp(&b.server)));
        each.truncate(LINES);
        View { from, to, step: ask.step, all, each, names, missed: Vec::new() }
    }

    /// The views of several servers as one. A server that is in more than one of them (it handed its numbers on) counts once, with the line that
    /// has it counting longest: what it says of itself, unless it lost something. `None` for no view.
    #[must_use]
    pub fn joined(views: &[View]) -> Option<View> {
        let first = views.first()?;
        let mut longest: BTreeMap<Option<ServerId>, u64> = BTreeMap::new();
        for line in views.iter().flat_map(|view| &view.each) {
            let up = longest.entry(line.server).or_insert(0);
            *up = (*up).max(line.total.get(UP_SECONDS));
        }
        // One that knows all servers knows more than the sum: which visitors were on two of them. But only when it is not behind: two servers
        // that lost sight of each other hours ago both know all, and neither knows what the other one counted since.
        let knows_all = |view: &&View| longest.iter().all(|(server, up)| view.each.iter().any(|line| line.server == *server && line.total.get(UP_SECONDS).saturating_add(BEHIND) >= *up));
        if let Some(whole) = views.iter().find(knows_all) {
            return Some(whole.clone());
        }
        let views: Vec<&View> = views.iter().filter(|view| view.step == first.step).collect();
        let width = first.step.hours();
        // The clock of one server may be an hour ahead.
        let from = views.iter().map(|view| view.from).min()?;
        let to = views.iter().map(|view| view.to).max()?;
        let steps = (to.saturating_sub(from).div_ceil(width) as usize).min(ROWS);
        let mut missed: Vec<String> = views.iter().flat_map(|view| view.missed.iter().cloned()).collect();
        let mut lines: BTreeMap<Option<ServerId>, (u32, &Line)> = BTreeMap::new();
        // A line without its rows ([`View::shorter`]) cannot be put together with others: only that its server counted is known.
        for (view, line) in views.iter().flat_map(|view| view.each.iter().map(move |line| (view, line))).filter(|(_, line)| !line.rows.is_empty()) {
            let known = lines.entry(line.server).or_insert((view.from, line));
            if line.total.get(UP_SECONDS) > known.1.total.get(UP_SECONDS) {
                *known = (view.from, line);
            }
        }
        for line in views.iter().flat_map(|view| &view.each) {
            if !lines.contains_key(&line.server) && !missed.contains(&line.name) {
                missed.push(line.name.clone());
            }
        }
        let mut all = Line { rows: vec![None; steps], ..Line::default() };
        let mut each = Vec::new();
        for (start, line) in lines.into_values() {
            let mut own = Line { rows: vec![None; steps], ..line.clone() };
            let shift = ((start - from) / width) as usize;
            for (at, row) in line.rows.iter().enumerate().filter_map(|(at, row)| Some((at + shift, row.as_ref()?))) {
                let (Some(slot), Some(sum)) = (own.rows.get_mut(at), all.rows.get_mut(at)) else { continue };
                *slot = Some(row.clone());
                sum.get_or_insert_with(Row::default).add(row);
            }
            all.total.add(&line.total);
            each.push(own);
        }
        all.rows = all.rows.into_iter().map(|row| row.map(Row::timed)).collect();
        // The total of a server says 1; the sum says how many there were at most, as in every view.
        all.total.servers = all.rows.iter().flatten().map(|row| row.servers).max().unwrap_or(0);
        all.total = all.total.timed();
        let ids: std::collections::BTreeSet<u8> = each.iter().flat_map(|line| line.names.keys().copied()).collect();
        let names = ids.into_iter().map(|id| (id, Names::joined(&each.iter().filter_map(|line| line.names.get(&id)).collect::<Vec<_>>()))).collect();
        each.sort_by(|a, b| a.name.cmp(&b.name).then(a.server.cmp(&b.server)));
        each.truncate(LINES);
        Some(View { from, to, step: first.step, all, each, names, missed })
    }

    /// The view without the rows and the names of the single servers. Their sums stay, and the rows of all together.
    #[must_use]
    pub fn shorter(&self) -> View {
        let each = self.each.iter().map(|line| Line { rows: Vec::new(), names: BTreeMap::new(), ..line.clone() }).collect();
        View { each, ..self.clone() }
    }

    /// The start of a step, in seconds since 1970.
    #[must_use]
    pub fn start(&self, step: usize) -> u64 {
        u64::from(self.from) * 3600 + step as u64 * u64::from(self.step.hours()) * 3600
    }

    /// The view as JSON, for a program that asked over a connection.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let names = |names: &BTreeMap<u8, Names>| {
            let one = |names: &Names| json!({ "seen": names.seen, "floor": names.floor, "best": names.best.iter().map(|best| json!([best.name, best.count, best.over, best.missed])).collect::<Vec<_>>() });
            Value::Object(names.iter().map(|(id, names)| (id.to_string(), one(names))).collect::<Map<_, _>>())
        };
        let line = |line: &Line| json!({ "server": line.server.map(ServerId::text), "name": line.name, "rows": line.rows.iter().map(|row| row.as_ref().map_or(Value::Null, Row::to_json)).collect::<Vec<_>>(), "total": line.total.to_json(), "names": names(&line.names) });
        json!({ "format": 1, "from": self.from, "to": self.to, "step": self.step.hours(), "all": line(&self.all), "each": self.each.iter().map(line).collect::<Vec<_>>(), "names": names(&self.names), "missed": self.missed })
    }

    /// The view of [`View::to_json`]; `None` for a value that is none.
    #[must_use]
    pub fn of_json(value: &Value) -> Option<View> {
        let hour = |key: &str| value[key].as_u64().and_then(|hour| u32::try_from(hour).ok());
        let text = |value: &Value, most: usize| value.as_str().map(|text| text.chars().filter(|c| !c.is_control()).take(most).collect::<String>());
        if value["format"] != 1 {
            return None;
        }
        let step = match value["step"].as_u64()? {
            1 => Span::Hour,
            24 => Span::Day,
            _ => return None,
        };
        let list = |value: &Value| {
            let best = value["best"].as_array()?.iter().take(NAMES).map(|one| Some(Best { name: text(one.get(0)?, super::top::NAME_BYTES)?, count: one.get(1)?.as_u64()?, over: one.get(2)?.as_u64()?, missed: one.get(3)?.as_u64()? })).collect::<Option<Vec<_>>>()?;
            Some(Names { seen: value["seen"].as_u64()?, floor: value["floor"].as_u64()?, best })
        };
        let names = |value: &Value| value.as_object()?.iter().take(super::cell::TOPS).map(|(id, one)| Some((id.parse().ok()?, list(one)?))).collect::<Option<BTreeMap<u8, Names>>>();
        let line = |value: &Value| {
            let rows = value["rows"].as_array()?.iter().take(ROWS).map(|row| if row.is_null() { Some(None) } else { Row::of_json(row).map(Some) }).collect::<Option<Vec<_>>>()?;
            Some(Line { server: value["server"].as_str().and_then(ServerId::parse), name: text(&value["name"], 100)?, rows, total: Row::of_json(&value["total"])?, names: names(&value["names"])? })
        };
        Some(View {
            from: hour("from")?,
            to: hour("to")?,
            step,
            all: line(&value["all"])?,
            each: value["each"].as_array()?.iter().take(LINES).map(line).collect::<Option<_>>()?,
            missed: value["missed"].as_array()?.iter().take(LINES).filter_map(|name| text(name, 100)).collect(),
            names: names(&value["names"])?,
        })
    }

    /// The rows as CSV: a line for each step of all servers together, then the same for each server. A step that nobody counted has empty
    /// fields. Times are in UTC and say so.
    #[must_use]
    pub fn csv(&self, columns: &[(&str, What)]) -> String {
        let mut out = String::from("start_utc,server");
        for (name, _) in columns {
            out.push(',');
            out.push_str(&field(name));
        }
        out.push_str("\r\n");
        for line in std::iter::once(&self.all).chain(&self.each) {
            for (at, row) in line.rows.iter().enumerate() {
                out.push_str(&stamp(self.from.saturating_add(u32::try_from(at).unwrap_or(0).saturating_mul(self.step.hours())), self.step));
                out.push(',');
                out.push_str(&field(&line.name));
                for (_, what) in columns {
                    out.push(',');
                    if let Some(row) = row {
                        out.push_str(&value_of(row, *what));
                    }
                }
                out.push_str("\r\n");
            }
        }
        out
    }

    /// A list of names as CSV.
    #[must_use]
    pub fn names_csv(&self, id: u8, title: &str) -> String {
        let mut out = format!("{},count,at_most_too_many,at_most_missed\r\n", field(title));
        for best in self.names.get(&id).into_iter().flat_map(|names| &names.best) {
            out.push_str(&format!("{},{},{},{}\r\n", field(&best.name), best.count, best.over, best.missed));
        }
        out
    }
}

fn value_of(row: &Row, what: What) -> String {
    match what {
        What::Count(id) => row.get(id).to_string(),
        What::Time(id, at) => row.times.get(&id).and_then(|two| two.get(at)).map_or_else(String::new, |micros| format!("{:.3}", *micros as f64 / 1000.0)),
        What::Crowd(kind) => row.crowds.get(&kind).map_or_else(String::new, u64::to_string),
    }
}

fn stamp(hour: u32, step: Span) -> String {
    let (year, month, day) = date_of(hour);
    match step {
        Span::Hour => format!("{year:04}-{month:02}-{day:02}T{:02}:00Z", hour % 24),
        Span::Day => format!("{year:04}-{month:02}-{day:02}"),
    }
}

/// A field of a CSV file. A text that a spreadsheet would take for a formula gets an apostrophe in front: the name of a page is chosen by
/// whoever asks for it.
pub(super) fn field(text: &str) -> String {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{text}") } else { text.to_string() };
    if text.contains([',', '"', '\n', '\r', ';']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}
