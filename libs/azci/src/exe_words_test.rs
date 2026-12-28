use super::*;

/// The rules of `CommandLineToArgvW` for the words after the program.
fn read(line: &str) -> Vec<String> {
    let (mut words, mut word, mut inside, mut any, mut slashes) = (Vec::new(), String::new(), false, false, 0usize);
    for c in line.chars() {
        if c == '\\' {
            slashes += 1;
            any = true;
            continue;
        }
        if c == '"' {
            word.push_str(&"\\".repeat(slashes / 2));
            if slashes % 2 == 1 { word.push('"') } else { inside = !inside }
            any = true;
        } else {
            word.push_str(&"\\".repeat(slashes));
            if (c == ' ' || c == '\t') && !inside {
                if any {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            } else {
                word.push(c);
                any = true;
            }
        }
        slashes = 0;
    }
    word.push_str(&"\\".repeat(slashes));
    if any {
        words.push(word);
    }
    words
}

#[test]
fn every_word_arrives_as_it_was() {
    let words: Vec<String> = ["plain", "", "two words", "a\"b", "\\", "end\\", "end two\\", "\\\\srv\\x y\\\\", "\\\"", "a\\\\\"b", "\"", "tab\there", "--x=\"1 2\""].map(str::to_string).to_vec();
    let line = line("C:\\Program Files\\x.exe", &words).unwrap();
    let mut want = vec!["C:\\Program Files\\x.exe".to_string()];
    want.extend(words);
    assert_eq!(read(&line), want, "{line}");
}

#[test]
fn a_line_that_windows_cuts_is_refused() {
    assert!(line("x", &["a".repeat(MOST_LINE)]).is_err());
}

#[test]
fn the_variables_are_sorted_and_the_first_of_two_counts() {
    let given = [("b", "2"), ("PATH", "ours"), ("Path", "theirs"), ("A", "1")].map(|(n, v)| (n.to_string(), v.to_string()));
    assert_eq!(String::from_utf16(&block(&given)).unwrap(), "A=1\0b=2\0PATH=ours\0\0");
    assert_eq!(block(&[]), [0, 0]);
}
