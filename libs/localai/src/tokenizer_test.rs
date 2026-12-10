use serde_json::json;

use super::{byte_chars, split, Tokenizer, TokenizerError, QWEN_PATTERN};

/// The words `split` makes of `text`, as text.
fn words(text: &str) -> Vec<&str> {
    split(text).into_iter().map(|(a, b)| &text[a..b]).collect()
}

/// A tokenizer file with the 256 byte tokens (ids 0 to 255, in byte order), the given merged tokens from id 256 and two added tokens.
fn mini_file(merges: &[(&str, &str)]) -> serde_json::Value {
    let chars = byte_chars();
    let mut vocab = serde_json::Map::new();
    for (b, c) in chars.iter().enumerate() {
        vocab.insert(c.to_string(), json!(b));
    }
    let mut next = 256;
    let mut list = Vec::new();
    for (a, b) in merges {
        let joined = format!("{a}{b}");
        if !vocab.contains_key(&joined) {
            vocab.insert(joined, json!(next));
            next += 1;
        }
        list.push(json!([a, b]));
    }
    json!({
        "added_tokens": [
            {"id": 300, "content": "<|im_start|>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
            {"id": 301, "content": "<think>", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": false},
        ],
        "normalizer": {"type": "NFC"},
        "pre_tokenizer": {"type": "Sequence", "pretokenizers": [
            {"type": "Split", "pattern": {"Regex": QWEN_PATTERN}, "behavior": "Isolated", "invert": false},
            {"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false},
        ]},
        "model": {"type": "BPE", "vocab": vocab, "merges": list},
    })
}

fn mini(merges: &[(&str, &str)]) -> Tokenizer {
    Tokenizer::from_json(&mini_file(merges).to_string()).expect("the mini file loads")
}

#[test]
fn words_are_words_with_their_leading_space_and_punctuation_apart() {
    assert_eq!(words("Hello world"), ["Hello", " world"]);
    assert_eq!(words("Hello, world!"), ["Hello", ",", " world", "!"]);
    assert_eq!(words("(abc)"), ["(abc", ")"]);
    assert_eq!(words("x=1.5"), ["x", "=", "1", ".", "5"]);
    assert_eq!(words("Grüße aus Tübingen"), ["Grüße", " aus", " Tübingen"]);
    assert_eq!(words("日本語です"), ["日本語です"]);
}

#[test]
fn every_number_is_a_word_of_its_own() {
    assert_eq!(words("12345"), ["1", "2", "3", "4", "5"]);
    assert_eq!(words("½ cup"), ["½", " cup"]);
    assert_eq!(words("a1"), ["a", "1"]);
}

#[test]
fn a_contraction_splits_off_in_any_case() {
    assert_eq!(words("don't"), ["don", "'t"]);
    assert_eq!(words("I'LL go"), ["I", "'LL", " go"]);
    assert_eq!(words("they're"), ["they", "'re"]);
    assert_eq!(words("it's"), ["it", "'s"]);
    // the first alternative that matches wins: the contraction comes before letters after an apostrophe
    assert_eq!(words("'sx"), ["'s", "x"]);
    assert_eq!(words("rock'n'roll"), ["rock", "'n", "'roll"]);
    assert_eq!(words("'"), ["'"]);
}

#[test]
fn the_long_s_counts_as_an_s_after_an_apostrophe() {
    assert_eq!(words("'ſ"), ["'ſ"]);
}

#[test]
fn symbols_take_the_newlines_after_them() {
    assert_eq!(words("end.\nNext"), ["end", ".\n", "Next"]);
    assert_eq!(words("a!?\r\n\r\nb"), ["a", "!?\r\n\r\n", "b"]);
    assert_eq!(words("a😀😀b"), ["a", "😀😀", "b"]);
    assert_eq!(words("$$$ 5"), ["$$$", " ", "5"]);
}

#[test]
fn white_space_gives_its_last_character_to_the_next_word() {
    // \s+(?!\S): the run without its last character, when something follows
    assert_eq!(words("a  b"), ["a", " ", " b"]);
    assert_eq!(words("a   b"), ["a", "  ", " b"]);
    assert_eq!(words("\tfoo"), ["\tfoo"]);
    assert_eq!(words("a \u{A0}b"), ["a", " ", "\u{A0}b"]);
    // at the end of the text the whole run is one word
    assert_eq!(words("ab   "), ["ab", "   "]);
    assert_eq!(words("   "), ["   "]);
    // one white space, then a number: it stands alone (\s+)
    assert_eq!(words("x 5"), ["x", " ", "5"]);
}

#[test]
fn a_run_with_a_newline_ends_at_its_last_newline() {
    // \s*[\r\n]+
    assert_eq!(words("hi\n\nthere"), ["hi", "\n\n", "there"]);
    assert_eq!(words("  \n  x"), ["  \n", " ", " x"]);
    assert_eq!(words("a \n b"), ["a", " \n", " b"]);
    assert_eq!(words("a\r\n"), ["a", "\r\n"]);
    assert_eq!(words("a\n  \n"), ["a", "\n  \n"]);
}

#[test]
fn the_words_cover_the_text_exactly() {
    for text in ["", "a", " ", "\n", "He said: \"it's 5 o'clock\"\r\n\r\n  Fine.  ", "😀 1 ½ x\u{200B}y  \u{3000}z", "\u{0301}a\u{0301} \u{0301}"] {
        let ranges = split(text);
        let mut at = 0;
        for (a, b) in &ranges {
            assert_eq!(*a, at, "a gap or an overlap in {text:?}");
            assert!(b > a, "an empty word in {text:?}");
            at = *b;
        }
        assert_eq!(at, text.len(), "{text:?}");
    }
}

#[test]
fn merges_are_applied_by_rank_and_the_leftmost_pair_first() {
    let t = mini(&[("h", "e"), ("l", "l"), ("he", "ll"), ("hell", "o"), ("\u{120}", "w")]);
    // hello = he ll o -> hell o -> hello
    assert_eq!(t.encode("hello"), [259]);
    assert_eq!(t.encode("hell"), [258]);
    assert_eq!(t.encode(" w"), [260]);
    assert_eq!(t.encode("hello world"), [259, 260, 111, 114, 108, 100]);
    let a = mini(&[("a", "a")]);
    assert_eq!(a.encode("aaa"), [256, 97]);
    assert_eq!(a.encode("aaaa"), [256, 256]);
}

#[test]
fn a_lower_rank_wins_over_a_pair_further_left() {
    // "abc": (b c) has rank 0, (a b) rank 1: b and c join first, a stays alone
    let t = mini(&[("b", "c"), ("a", "b")]);
    assert_eq!(t.encode("abc"), [97, 256]);
    let u = mini(&[("a", "b"), ("b", "c")]);
    assert_eq!(u.encode("abc"), [256, 99]);
}

#[test]
fn a_very_long_word_does_not_take_quadratic_time() {
    let t = mini(&[("a", "b")]);
    let text = "ab".repeat(200_000);
    let ids = t.encode(&text);
    assert_eq!(ids.len(), 200_000);
    assert!(ids.iter().all(|&i| i == 256));
}

#[test]
fn added_tokens_are_found_in_the_raw_text() {
    let t = mini(&[("h", "e")]);
    assert_eq!(t.encode("<|im_start|>he"), [300, 256]);
    assert_eq!(t.encode("he<think>he"), [256, 301, 256]);
    assert_eq!(t.encode("<|im_start|><|im_start|>"), [300, 300]);
    // not an added token: ordinary text
    assert_ne!(t.encode("<|im_start|"), [300]);
    assert_eq!(t.token_id("<think>"), Some(301));
    assert_eq!(t.token_id("<nope>"), None);
}

#[test]
fn normalization_runs_on_the_pieces_between_added_tokens() {
    let t = mini(&[]);
    // a + combining diaeresis is the one character U+00E4: two bytes, not three
    assert_eq!(t.encode("a\u{308}"), t.encode("\u{E4}"));
    assert_eq!(t.encode("a\u{308}").len(), 2);
}

#[test]
fn decoding_leaves_the_special_tokens_out_and_joins_bytes() {
    let t = mini(&[("h", "e")]);
    let ids = t.encode("<|im_start|>hé<think>");
    assert_eq!(t.decode(&ids), "hé<think>");
    assert!(t.is_special(300));
    assert!(!t.is_special(301));
    assert_eq!(t.decode_bytes(&t.encode("ä")), "ä".as_bytes());
    // an id outside the vocabulary is left out
    assert_eq!(t.decode(&[999_999, 104]), "h");
    assert_eq!(t.vocab_size(), 302);
}

#[test]
fn text_over_the_cap_is_cut_at_a_character_and_the_note_says_how_much() {
    let t = mini(&[]);
    let (ids, note) = t.encode_capped("ab", 100);
    assert_eq!((ids.len(), note), (2, None));
    let (ids, note) = t.encode_capped("aäb", 2);
    // 'a' is one byte, 'ä' two: the cut falls inside 'ä', so only "a" is read
    assert_eq!(ids.len(), 1);
    let note = note.expect("a note");
    assert_eq!((note.key, note.asked, note.used), ("ai-limit-input-chars", 3, 1));
}

#[test]
fn a_file_that_asks_for_something_else_is_refused() {
    let mut f = mini_file(&[]);
    f["normalizer"] = json!({"type": "Lowercase"});
    assert_eq!(Tokenizer::from_json(&f.to_string()).unwrap_err(), TokenizerError::Unsupported("a normalizer other than NFC"));
    let mut f = mini_file(&[]);
    f["pre_tokenizer"]["pretokenizers"][0]["pattern"]["Regex"] = json!("\\s+");
    assert!(matches!(Tokenizer::from_json(&f.to_string()), Err(TokenizerError::Unsupported(_))));
    let mut f = mini_file(&[]);
    f["model"]["type"] = json!("WordPiece");
    assert!(matches!(Tokenizer::from_json(&f.to_string()), Err(TokenizerError::Unsupported(_))));
    let mut f = mini_file(&[]);
    f["added_tokens"][0]["lstrip"] = json!(true);
    assert!(matches!(Tokenizer::from_json(&f.to_string()), Err(TokenizerError::Unsupported(_))));
    assert!(matches!(Tokenizer::from_json("{"), Err(TokenizerError::Json(_))));
}

#[test]
fn a_merge_that_names_a_missing_token_is_malformed() {
    let mut f = mini_file(&[("a", "b")]);
    f["model"]["merges"] = json!([["a", "zzz"]]);
    assert!(matches!(Tokenizer::from_json(&f.to_string()), Err(TokenizerError::Malformed(_))));
    // the older spelling of a merge, "a b", reads too
    let mut f = mini_file(&[("a", "b")]);
    f["model"]["merges"] = json!(["a b"]);
    let t = Tokenizer::from_json(&f.to_string()).unwrap();
    assert_eq!(t.encode("ab"), [256]);
}

/// The reference ids of the `tokenizers` library for the texts of `bench/py/tok_ref.py`. Run by the bench job with the two files
/// named in the environment: `cargo test -p azlin-localai --features bench-inputs --release --lib tokenizer_parity`.
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs a tokenizer.json and the reference ids (feature bench-inputs, bench/run.sh tokenizer)")]
fn tokenizer_parity_with_the_reference_is_complete() {
    let json_path = std::env::var("AZUL_LOCALAI_TOKENIZER_JSON").expect("AZUL_LOCALAI_TOKENIZER_JSON");
    let ref_path = std::env::var("AZUL_LOCALAI_TOKENIZER_REF").expect("AZUL_LOCALAI_TOKENIZER_REF");
    let t = Tokenizer::from_json(&std::fs::read_to_string(json_path).unwrap()).unwrap();
    #[derive(serde::Deserialize)]
    struct Reference {
        texts: Vec<String>,
        ids: Vec<Vec<u32>>,
        groups: Vec<String>,
    }
    let reference: Reference = serde_json::from_str(&std::fs::read_to_string(ref_path).unwrap()).unwrap();
    assert_eq!(reference.texts.len(), reference.ids.len());
    assert!(reference.texts.len() > 500, "the reference is too small: {}", reference.texts.len());
    let mut wrong = Vec::new();
    let mut per_group: std::collections::BTreeMap<&str, (usize, usize)> = std::collections::BTreeMap::new();
    for (i, (text, want)) in reference.texts.iter().zip(&reference.ids).enumerate() {
        let got = t.encode(text);
        let entry = per_group.entry(reference.groups[i].as_str()).or_default();
        entry.0 += 1;
        if &got == want {
            entry.1 += 1;
        } else {
            let at = got.iter().zip(want).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
            wrong.push(format!("#{i} [{}] first difference at token {at}: got {:?} want {:?} in {:?}", reference.groups[i], &got[at.saturating_sub(2)..(at + 4).min(got.len())], &want[at.saturating_sub(2)..(at + 4).min(want.len())], text.chars().take(80).collect::<String>()));
        }
    }
    for (group, (all, ok)) in &per_group {
        println!("PARITY {group}: {ok}/{all}");
    }
    println!("PARITY total: {}/{}", reference.texts.len() - wrong.len(), reference.texts.len());
    assert!(wrong.is_empty(), "{} texts differ:\n{}", wrong.len(), wrong.iter().take(15).cloned().collect::<Vec<_>>().join("\n"));
}
