use super::*;

/// At least one sign of each kind that a window does not show as what it is.
static OF_EACH_KIND: [(&str, &[char]); 4] = [
    ("a new line", &['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']),
    ("the other direction", &['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}']),
    ("no width", &['\u{ad}', '\u{34f}', '\u{180e}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{206a}', '\u{fe0f}', '\u{feff}', '\u{fff9}', '\u{e0001}', '\u{e0100}']),
    ("a gap", &['\t', '\u{a0}', '\u{1680}', '\u{2003}', '\u{202f}', '\u{205f}', '\u{2800}', '\u{3000}', '\u{3164}', '\u{ffa0}']),
];

#[test]
fn a_blank_stands_for_every_sign_that_a_person_does_not_see() {
    for (kind, signs) in OF_EACH_KIND {
        for sign in signs {
            let text = format!("shop{sign}evil");
            assert_eq!(seen(&text).collect::<String>(), "shop evil", "{kind}: {sign:?}");
            let many = format!("shop{}evil", sign.to_string().repeat(200));
            assert_eq!(seen(&many).collect::<String>(), "shop evil", "{kind}: a row of {sign:?} makes no more room than one");
        }
    }
    let mixed = "a\u{2028} \u{2028} \u{200b} b";
    assert_eq!(seen(mixed).collect::<String>(), "a b", "blanks between them make no more room");
}

#[test]
fn what_a_person_reads_stays_as_it_is() {
    for text in ["npm publish  --tag next", "Gr\u{fc}\u{df}e aus K\u{f6}ln", "u\u{308}ber", "\u{4e16}\u{754c}", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}", "\u{1f600} (\u{201e}x\u{201c}) \u{2013} \\n"] {
        assert_eq!(seen(text).collect::<String>(), text);
    }
}

#[test]
fn a_question_has_only_letters_whose_width_is_known() {
    for (kind, signs) in OF_EACH_KIND {
        for sign in signs {
            assert_eq!(written_out(&format!("shop{sign}evil")), format!("shop\\u{{{:x}}}evil", u32::from(*sign)), "{kind}");
        }
    }
    // very wide, an accent of its own, a picture, a letter that is written from right to left, one that no font has
    for (sign, number) in [("\u{1242b}", "1242b"), ("\u{fdfd}", "fdfd"), ("\u{301}", "301"), ("\u{1f600}", "1f600"), ("\u{5e9}", "5e9"), ("\u{e000}", "e000")] {
        assert_eq!(written_out(sign), format!("\\u{{{number}}}"));
        assert_eq!(written_out(&written_out(sign)), written_out(sign));
    }
    for text in ["npm publish  --tag next \\n ~!", "Gr\u{fc}\u{df}e aus K\u{f6}ln", "\u{395}\u{3bb}\u{3bb}\u{3ac}\u{3b4}\u{3b1}", "\u{41a}\u{438}\u{457}\u{432}", "\u{4e16}\u{754c} \u{304b}\u{306a} \u{d55c}", "(\u{201e}x\u{201c}) \u{2013} \u{2026}"] {
        assert_eq!(written_out(text), text);
    }
    assert_eq!(question("approve a:\n  host a.example\r\n\u{2028}"), "approve a: host a.example \\u{2028}");
}
