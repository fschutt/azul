//! Judges words from the standard input, one in a line: `cargo run -p azlin-spell --example words -- AFF DIC LANG < words.txt`.
//! Each line of the answer is `1` (right), `0` (wrong) or `?` (not judged) and the word: to compare it with another program.

use std::io::{BufRead, Write};

use azul_spell::{build::Source, Dictionary, Verdict};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [aff, dic, lang] = args.as_slice() else {
        eprintln!("words AFF DIC LANG < words.txt");
        std::process::exit(2);
    };
    let (aff, dic) = (std::fs::read(aff).expect("the .aff file"), std::fs::read(dic).expect("the .dic file"));
    let (d, _) = Dictionary::build(&Source { lang, version: "", aff: &aff, dic: &dic }).expect("a dictionary");
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for word in std::io::stdin().lock().lines() {
        let word = word.expect("text");
        let sign = match d.check(&word) {
            Verdict::Right => '1',
            Verdict::Wrong => '0',
            Verdict::Unsure => '?',
        };
        writeln!(out, "{sign} {word}").expect("the standard output");
    }
}
