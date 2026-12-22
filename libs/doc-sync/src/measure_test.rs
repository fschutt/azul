//! Sizes and times for a document of 200 pages: `cargo test --release -- --ignored --nocapture measure`.

use std::time::Instant;

use crate::{
    model::read,
    op::{Attrs, Owner, Value},
    sim::{body, members, person, Rng},
    state::State,
    Block, Entry, Node, Replica,
};

fn ms(from: Instant) -> f64 {
    from.elapsed().as_secs_f64() * 1_000.0
}

fn kib(n: usize) -> f64 {
    n as f64 / 1_024.0
}

/// 200 pages of 10 paragraphs of about 300 characters.
fn pages(rng: &mut Rng) -> Vec<Block> {
    let words = ["the", "document", "is", "written", "by", "several", "people", "at", "once", "and", "nothing", "gets", "lost"];
    let paragraph = |rng: &mut Rng, k: u64| {
        let mut text = String::new();
        while text.len() < 295 {
            text.push_str(words[rng.below(words.len() as u64) as usize]);
            text.push(' ');
        }
        Block::plain(&text).with("kind", Value::text(if k % 10 == 0 { "h2" } else { "p" }))
    };
    (0..2_000).map(|k| paragraph(rng, k)).collect()
}

/// Puts everything into the log; returns the bytes of the lines.
fn drain(r: &mut Replica, others: &mut [&mut Replica], log: &mut Vec<Entry>) -> usize {
    let members = members(3);
    let mut bytes = 0;
    while let Some(line) = r.line_to_add() {
        bytes += line.len();
        let entry = Entry { number: log.len() as u64 + 1, by: r.me().person, rights: 0, body: line };
        r.fold(&entry, &members).expect("folds");
        others.iter_mut().for_each(|o| {
            o.fold(&entry, &members).expect("folds");
        });
        log.push(entry);
    }
    bytes
}

#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "prints numbers")]
fn measure() {
    let mut rng = Rng(1);
    let blocks = pages(&mut rng);
    let chars: usize = blocks.iter().map(|b| b.text().chars().count()).sum();
    let node = Node::default().with_text("body", blocks);
    let (mut a, mut b) = (Replica::new(person(0), 1), Replica::new(person(1), 2));
    let mut log = Vec::new();

    let t = Instant::now();
    a.edit(1, false, |e| e.become_node(Owner::Root, &node)).expect("becomes");
    println!("200 pages, {chars} characters, 2000 paragraphs: taken in {:.0} ms", ms(t));
    let bytes = drain(&mut a, &mut [&mut b], &mut log);
    println!("log: {} lines, {:.0} KiB", log.len(), kib(bytes));
    let state = a.settled().encode();
    println!("snapshot: {:.0} KiB ({:.3} bytes a character)", kib(state.len()), state.len() as f64 / chars as f64);
    let t = Instant::now();
    let opened = State::decode(&state).expect("reads");
    println!("opened from it: {:.1} ms; shown whole: {:.1} ms", ms(t), {
        let t = Instant::now();
        assert!(read(&opened, Owner::Root).same(&node));
        ms(t)
    });

    // Typing a letter at a time in the middle, and as an app does it that hands over the whole document.
    let t = Instant::now();
    for k in 0..2_000 {
        a.edit(2, true, |e| e.text(&body(), 300_000 + k, "x", &Attrs::default())).expect("types");
    }
    println!("a letter: {:.4} ms; its steps for the peers: {} bytes", ms(t) / 2_000.0, a.tell().last().map_or(0, |c| c.encode().len()));
    let mut whole = a.read();
    let t = Instant::now();
    for _ in 0..10 {
        whole.texts.get_mut("body").expect("body")[1_000].pieces[0].text.push('y');
        a.edit(3, true, |e| e.become_node(Owner::Root, &whole)).expect("becomes");
    }
    println!("a letter by the whole document: {:.1} ms", ms(t) / 10.0);
    drain(&mut a, &mut [&mut b], &mut log);

    // Two people edit all over it for a long time: 20,000 edits, words in and words out.
    let (t, mut edits, first) = (Instant::now(), 0u32, log.len());
    let mut bytes = 0;
    for round in 0..1_000u64 {
        for r in [&mut a, &mut b] {
            for _ in 0..10 {
                let len = r.state().places[&body()].len();
                let at = rng.below(len - 40);
                edits += 1;
                if edits % 2 == 0 {
                    r.edit(10 + round, false, |e| e.delete(&body(), at, 6)).expect("deletes");
                } else {
                    r.edit(10 + round, false, |e| e.text(&body(), at, "words ", &Attrs::default())).expect("types");
                }
            }
        }
        bytes += drain(&mut a, &mut [&mut b], &mut log);
        bytes += drain(&mut b, &mut [&mut a], &mut log);
    }
    println!(
        "{edits} edits of two people: {:.2} ms each with both copies, {} lines, {:.0} KiB ({:.0} bytes an edit)",
        ms(t) / f64::from(edits),
        log.len() - first,
        kib(bytes),
        bytes as f64 / f64::from(edits)
    );
    assert!(a.settled().encode() == b.settled().encode());
    let before = a.settled().encode();
    let mut after = a.settled().clone();
    let t = Instant::now();
    after.cut(after.line);
    let time = ms(t);
    let small = after.encode();
    let shown = read(&after, Owner::Root);
    assert!(shown.same(&a.read()));
    let now: usize = shown.texts["body"].iter().map(|b| b.text().chars().count()).sum();
    println!(
        "snapshot with all of it kept: {:.0} KiB; after letting go: {:.0} KiB for {now} characters, in {time:.0} ms",
        kib(before.len()),
        kib(small.len())
    );
    let t = Instant::now();
    let _opened = State::decode(&before).expect("reads");
    println!("opened with all of it kept: {:.0} ms", ms(t));
    let members = members(3);
    let t = Instant::now();
    let mut late = Replica::new(person(2), 3);
    log.iter().for_each(|e| {
        late.fold(e, &members).expect("folds");
    });
    println!("the whole log from the start, {} lines: {:.0} ms", log.len(), ms(t));
}

#[test]
fn a_document_stays_small_however_often_it_is_edited() {
    let members = members(1);
    let mut r = Replica::new(person(0), 1);
    let mut rng = Rng(3);
    let mut number = 0;
    let mut sizes = Vec::new();
    for round in 0..40u64 {
        for _ in 0..150 {
            let len = r.state().places.get(&body()).map_or(0, |s| s.len());
            if len > 400 {
                let at = rng.below(len - 10);
                r.edit(round, false, |e| e.delete(&body(), at, 7)).expect("deletes");
            } else {
                let at = rng.below(len + 1);
                r.edit(round, false, |e| e.text(&body(), at, "seven c", &Attrs::default())).expect("types");
            }
            let bold = Value::Bool(rng.one_in(2));
            let len = r.state().places[&body()].len();
            let at = rng.below(len);
            r.edit(round, false, |e| e.format(&body(), at, 1 + rng.below(len - at), "b", bold)).expect("formats");
        }
        while let Some(body) = r.line_to_add() {
            number += 1;
            r.fold(&Entry { number, by: person(0), rights: 0, body }, &members).expect("folds");
        }
        let mut state = r.settled().clone();
        state.cut(state.line);
        sizes.push(state.encode().len());
        // The document goes on from there, as everybody's does after a snapshot.
        r = Replica::open(person(0), 100 + round, Some(&state.encode()), None, &members).expect("opens");
        number = r.line();
    }
    let most = sizes.iter().max().copied().unwrap_or(0);
    assert!(most < 12_000, "about 400 characters after 12000 edits: {sizes:?}");
    assert!(sizes[39] < 2 * sizes[2].max(3_000), "{sizes:?}");
}
