//! The numbers of a dictionary: time to compile and to load, memory, time for a word and for its suggestions.
//!
//! ```text
//! cargo run --release -p azlin-spell --example bench                    a made-up word list as long as the German one
//! cargo run --release -p azlin-spell --example bench -- AFF DIC LANG    a dictionary of your own
//! ```
//!
//! The made-up list is the same in every run: 258,200 words of German syllables with the affixes and the compound flags of the test
//! fixture. It has the size of a real list and not its words, so it says how fast the code is and nothing about how good a list is.

use std::{
    fmt::Write as _,
    fs,
    hint::black_box,
    time::{Duration, Instant},
};

use azul_spell::{build::Source, compile, Dictionary, SuggestLimits, Verdict};

const WORDS: usize = 258_200;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

/// Words of two to five syllables; every third may be a part of compounds.
fn made_up() -> Vec<u8> {
    let (heads, vowels, tails) = (
        ["b", "br", "d", "f", "fl", "g", "gr", "h", "k", "kl", "l", "m", "n", "p", "pr", "r", "s", "sch", "st", "t", "tr", "w", "z"],
        ["a", "e", "i", "o", "u", "ä", "ö", "ü", "ei", "au", "ie"],
        ["", "", "", "n", "r", "l", "t", "s", "ch", "ng", "rt", "nd", "ß"],
    );
    let mut dice = Dice(0x0a21);
    let mut out = format!("{WORDS}\n");
    for i in 0..WORDS {
        let mut word = String::new();
        for _ in 0..2 + dice.roll(4) {
            word.push_str(heads[dice.roll(heads.len())]);
            word.push_str(vowels[dice.roll(vowels.len())]);
            word.push_str(tails[dice.roll(tails.len())]);
        }
        let flags = match i % 3 {
            0 => ["Sx", "Px1", "Nx2", "EQx"][dice.roll(4)],
            1 => ["Soyz", "Poyz6", "Noz7", "EQoyz"][dice.roll(4)],
            _ => ["A", "VTG", "AU", "N"][dice.roll(4)],
        };
        if i % 3 != 1 {
            let mut letters = word.chars();
            if let Some(c) = letters.next().filter(|_| i % 3 == 0) {
                word = c.to_uppercase().chain(letters).collect();
            }
        }
        let _ = writeln!(out, "{word}/{flags}");
    }
    out.into_bytes()
}

/// Memory of this program in KiB (Linux), now and at its highest.
fn memory() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/self/status").ok()?;
    let row = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse().ok());
    Some((row("VmRSS:")?, row("VmHWM:")?))
}

fn percent(times: &mut [Duration], p: usize) -> Duration {
    times.sort_unstable();
    times.get(times.len().saturating_sub(1) * p / 100).copied().unwrap_or_default()
}

fn speed(d: &Dictionary, name: &str, words: &[String]) {
    let mut times = Vec::with_capacity(words.len());
    let mut right = 0;
    // once to warm up, once to measure
    for w in words {
        black_box(d.check(w));
    }
    for w in words {
        let t = Instant::now();
        right += usize::from(black_box(d.check(w)) == Verdict::Right);
        times.push(t.elapsed());
    }
    let sum: Duration = times.iter().sum();
    println!(
        "check   | {name:<22} | {:>6} words, {right:>6} right | mean {:>8.2?} | p50 {:>8.2?} | p99 {:>8.2?} | max {:>8.2?}",
        words.len(),
        sum / words.len().max(1) as u32,
        percent(&mut times, 50),
        percent(&mut times, 99),
        percent(&mut times, 100),
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let fixture_aff = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/de.aff");
    let (aff, dic, lang) = match args.as_slice() {
        [aff, dic, lang] => (fs::read(aff).expect("the .aff file"), fs::read(dic).expect("the .dic file"), lang.as_str()),
        _ => (fs::read(fixture_aff).expect("the fixture"), made_up(), "de_DE"),
    };
    let before = memory();
    let t = Instant::now();
    let (bytes, report) = compile(&Source { lang, version: "bench", aff: &aff, dic: &dic }).expect("a dictionary");
    println!("compile | {:?} | .dic {} bytes -> {} bytes", t.elapsed(), dic.len(), bytes.len());
    println!("report  | {} words, {} skipped, {} rules, {} flag sets, ignored {:?}, notes {:?}", report.words, report.skipped, report.affix_rules, report.flag_sets, report.ignored, report.notes);
    if let (Some(a), Some(b)) = (before, memory()) {
        println!("memory  | {} KiB before, at most {} KiB while compiling", a.0, b.1);
    }
    let path = std::env::temp_dir().join(format!("azlin-spell-bench-{}.azspell", std::process::id()));
    fs::write(&path, &bytes).expect("a file in the temporary folder");
    drop(bytes);
    let mut loads: Vec<Duration> = (0..20)
        .map(|_| {
            let t = Instant::now();
            black_box(Dictionary::open(&path).expect("the compiled file"));
            t.elapsed()
        })
        .collect();
    let d = Dictionary::open(&path).expect("the compiled file");
    let _ = fs::remove_file(&path);
    println!("load    | median {:?}, slowest of 20 {:?} | holds {} KiB", percent(&mut loads, 50), percent(&mut loads, 100), d.memory_bytes() / 1024);

    // words of the list, with a mistake, and two of them in one
    let text: String = if report_is_latin(&aff) { dic.iter().map(|b| char::from(*b)).collect() } else { String::from_utf8_lossy(&dic).into_owned() };
    let list: Vec<&str> = text.lines().skip(1).filter(|l| !l.starts_with(['#', '\t'])).filter_map(|l| l.split(['/', '\t']).next()).filter(|w| w.chars().count() > 3).collect();
    let mut dice = Dice(0xbe4c);
    let mut pick = |n: usize| -> Vec<String> { (0..n).map(|_| list[dice.roll(list.len())].to_string()).collect() };
    let plain = pick(20_000);
    let (heads, tails) = (pick(20_000), pick(20_000));
    let joined: Vec<String> = heads.iter().zip(&tails).map(|(a, b)| format!("{a}{}", b.to_lowercase())).collect();
    let mut dice = Dice(0x77);
    let slips: Vec<String> = plain
        .iter()
        .map(|w| {
            let mut letters: Vec<char> = w.chars().collect();
            let at = 1 + dice.roll(letters.len() - 2);
            letters.swap(at, at + 1);
            letters.insert(at, ['x', 'q', 'e', 'n'][dice.roll(4)]);
            letters.into_iter().collect()
        })
        .collect();
    speed(&d, "words of the list", &plain);
    speed(&d, "two words in one", &joined);
    speed(&d, "with two mistakes", &slips);
    // a letter left out, and the two mistakes from above; the word itself must be among the suggestions
    let known: Vec<(&String, &String)> = plain.iter().zip(&slips).filter(|(w, _)| d.check(w) == Verdict::Right).take(300).collect();
    let mut dice = Dice(0x1e7);
    let one: Vec<(&String, String)> = known
        .iter()
        .map(|(w, _)| {
            let mut letters: Vec<char> = w.chars().collect();
            letters.remove(1 + dice.roll(letters.len() - 1));
            (*w, letters.into_iter().collect::<String>())
        })
        .filter(|(_, slip)| d.check(slip) == Verdict::Wrong)
        .collect();
    let two: Vec<(&String, String)> = known.iter().map(|(w, slip)| (*w, (*slip).clone())).filter(|(_, slip)| d.check(slip) == Verdict::Wrong).collect();
    for (name, list) in [("a letter missing", &one), ("two mistakes", &two)] {
        for time in [SuggestLimits::default().time, Duration::from_secs(2)] {
            let limits = SuggestLimits { time, ..SuggestLimits::default() };
            let (mut times, mut first, mut among) = (Vec::new(), 0, 0);
            for (word, slip) in list {
                let t = Instant::now();
                let found = d.suggest(slip, &limits);
                times.push(t.elapsed());
                first += usize::from(found.first() == Some(*word));
                among += usize::from(found.contains(word));
            }
            println!(
                "suggest | {name:<16} | cap {time:>5.0?} | {} words, the word first {first}, among them {among} | p50 {:>6.1?} | p99 {:>6.1?} | max {:>6.1?}",
                list.len(),
                percent(&mut times, 50),
                percent(&mut times, 99),
                percent(&mut times, 100),
            );
        }
    }
    if let Some((now, _)) = memory() {
        println!("memory  | {now} KiB at the end, the word list in memory twice for this test");
    }
}

fn report_is_latin(aff: &[u8]) -> bool {
    !String::from_utf8_lossy(aff).lines().any(|l| l.trim_start_matches('\u{feff}').starts_with("SET UTF-8"))
}
