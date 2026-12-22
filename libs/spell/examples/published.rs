//! Installs every dictionary of the catalog from a folder with the downloads and measures it: does each file have the size and the digest the
//! catalog says, does it compile, how long do a load, a word and a correction take?
//!
//! ```text
//! cargo run --release -p azlin-spell --example published -- FOLDER_WITH_THE_DOWNLOADS EMPTY_FOLDER [TEXT.de TEXT.en]
//! ```
//!
//! The folder holds the files under the last part of their addresses (`curl -O`). With texts, their words are checked too.

use std::{
    fs,
    hint::black_box,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azul_spell::{
    catalog::{Download, CATALOG},
    store::{DictStore, Fetch},
    words::{words, WordOptions},
    Dictionary, SpellError, SuggestLimits, Verdict,
};
use azul_storage::lock::LockDir;

struct Folder(PathBuf);

impl Fetch for Folder {
    fn fetch(&self, what: &Download) -> Result<Vec<u8>, SpellError> {
        let name = what.url.rsplit('/').next().unwrap_or_default();
        fs::read(self.0.join(name)).map_err(|e| SpellError::Fetch(format!("{name}: {e}")))
    }
}

/// Memory of this program in KiB (Linux).
fn rss() -> u64 {
    let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

fn percent(times: &mut [Duration], p: usize) -> Duration {
    times.sort_unstable();
    times.get(times.len().saturating_sub(1) * p / 100).copied().unwrap_or_default()
}

fn time_words(d: &Dictionary, name: &str, list: &[String]) {
    let mut times = Vec::new();
    let (mut right, mut unsure) = (0, 0);
    for w in list {
        black_box(d.check(w));
    }
    for w in list {
        let t = Instant::now();
        let v = black_box(d.check(w));
        times.push(t.elapsed());
        right += usize::from(v == Verdict::Right);
        unsure += usize::from(v == Verdict::Unsure);
    }
    let mean = times.iter().sum::<Duration>() / list.len().max(1) as u32;
    println!(
        "  check {name:<18} {:>6} words, {right} right, {unsure} not judged | mean {mean:.1?} | 99 % {:.1?} | max {:.1?}",
        list.len(),
        percent(&mut times, 99),
        percent(&mut times, 100)
    );
}

fn time_corrections(d: &Dictionary, name: &str, pairs: &[(String, String)]) {
    let limits = SuggestLimits { words: 5, ..SuggestLimits::default() };
    let (mut times, mut first, mut among) = (Vec::new(), 0, 0);
    for (word, slip) in pairs {
        let t = Instant::now();
        let found = d.suggest(slip, &limits);
        times.push(t.elapsed());
        first += usize::from(found.first() == Some(word));
        among += usize::from(found.contains(word));
    }
    println!(
        "  correct {name:<16} {} words, first {first}, among five {among} | median {:.1?} | 99 % {:.1?} | max {:.1?}",
        pairs.len(),
        percent(&mut times, 50),
        percent(&mut times, 99),
        percent(&mut times, 100)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, root, texts @ ..] = args.as_slice() else {
        eprintln!("published FOLDER_WITH_THE_DOWNLOADS EMPTY_FOLDER [TEXT.de TEXT.en]");
        std::process::exit(2);
    };
    let root = Path::new(root);
    let store = DictStore::new(root.join("dictionaries"), LockDir::new(root.join("locks")));
    for spec in CATALOG {
        let t = Instant::now();
        let report = store.install(spec, &Folder(from.into()), &|_| {}, &|| false).expect("an install");
        println!("{}: {} bytes to fetch, checked and compiled in {:.0?}; {} words, {} left out, {} rules, not done: {:?}, notes: {:?}", spec.id, spec.total_bytes(), t.elapsed(), report.words, report.skipped, report.affix_rules, report.ignored, report.notes);
        let mut loads: Vec<Duration> = (0..10)
            .map(|_| {
                let t = Instant::now();
                black_box(store.open(spec).expect("the dictionary"));
                t.elapsed()
            })
            .collect();
        let before = rss();
        let d = store.open(spec).expect("the dictionary");
        println!("  load median {:.1?}, slowest {:.1?} | holds {} KiB, the program grew by {} KiB", percent(&mut loads, 50), percent(&mut loads, 100), d.memory_bytes() / 1024, rss().saturating_sub(before));
        println!("  papers {:?}", store.papers(spec).iter().map(|(n, t)| (*n, t.len())).collect::<Vec<_>>());

        // the words of the list, and those with a slip in them
        let dic = fs::read_dir(root.join("dictionaries").join(spec.id)).expect("the folder").flatten().map(|e| e.path().join(spec.dic.name)).find(|p| p.is_file()).expect("the word list");
        let bytes = fs::read(dic).expect("the word list");
        let text = String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| char::from(*b)).collect());
        let all: Vec<&str> = text.lines().skip(1).filter(|l| !l.starts_with(['#', '\t'])).filter_map(|l| l.split('/').next()).filter(|w| w.chars().count() > 4 && w.chars().all(char::is_alphabetic)).collect();
        let list: Vec<String> = all.iter().step_by((all.len() / 5_000).max(1)).map(|w| (*w).to_string()).collect();
        time_words(&d, "words of the list", &list);
        for (path, _) in texts.iter().zip(["de", "en"]).filter(|(_, l)| spec.id.starts_with(l)) {
            let text = fs::read_to_string(path).expect("a text");
            let found: Vec<String> = text.split_inclusive('\n').flat_map(|p| words(p, WordOptions::default(), &[])).map(|w| w.text.to_string()).collect();
            time_words(&d, "words of a text", &found);
        }
        let slip = |w: &str, i: usize, two: bool| {
            let mut c: Vec<char> = w.chars().collect();
            let at = 1 + i % (c.len() - 2);
            if two {
                c.swap(at, at + 1);
                c.insert(at, 'e');
            } else {
                c.remove(at);
            }
            c.into_iter().collect::<String>()
        };
        let pairs = |two: bool| -> Vec<(String, String)> {
            list.iter()
                .enumerate()
                .filter(|(_, w)| d.check(w) == Verdict::Right)
                .map(|(i, w)| (w.clone(), slip(w, i, two)))
                .filter(|(_, s)| d.check(s) == Verdict::Wrong)
                .take(400)
                .collect()
        };
        time_corrections(&d, "a letter missing", &pairs(false));
        time_corrections(&d, "two mistakes", &pairs(true));
    }
}
