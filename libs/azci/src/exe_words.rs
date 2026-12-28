//! The words of a program as the one line that Windows starts it with, and its variables as the block that goes with it.

/// The most characters of the line of a program that starts under another account (`CreateProcessWithLogonW` reads 1024 in one of its two parts, and
/// 32767 is the most that any program gets).
pub const MOST_LINE: usize = 32_766;

/// One word, written so that the C library of Windows reads it as it was (`CommandLineToArgvW`).
fn quoted(word: &str) -> String {
    if !word.is_empty() && !word.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return word.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in word.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // each backslash before a quote counts twice, and the quote gets one of its own
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                out.push('"');
                slashes = 0;
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
                out.push(c);
                continue;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The line for `program` and its words.
pub fn line(program: &str, words: &[String]) -> Result<String, String> {
    let line = std::iter::once(quoted(program)).chain(words.iter().map(|word| quoted(word))).collect::<Vec<_>>().join(" ");
    if line.encode_utf16().count() > MOST_LINE {
        return Err(format!("the words of the program are over the {MOST_LINE} characters that Windows takes"));
    }
    Ok(line)
}

/// The variables in the form that Windows reads: sorted by name without case, each with a zero after it, and one more at the end. The first of two with
/// the same name counts.
pub fn block(variables: &[(String, String)]) -> Vec<u16> {
    let mut sorted: Vec<(String, &(String, String))> = variables.iter().map(|one| (one.0.to_uppercase(), one)).collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted.dedup_by(|later, first| later.0 == first.0);
    let mut out: Vec<u16> = sorted.iter().flat_map(|(_, (name, value))| format!("{name}={value}\0").encode_utf16().collect::<Vec<_>>()).collect();
    if out.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(test)]
#[path = "exe_words_test.rs"]
mod tests;
