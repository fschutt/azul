//! Text for a terminal. What a workflow, a job or a node wrote (a step name, a job id, the last line of a log) is shown as plain text.

use std::{iter::Peekable, str::Chars};

/// `text` as plain text: an escape sequence is dropped (CSI, the string forms OSC, DCS, SOS, PM and APC up to BEL or ST, and the short
/// forms of two characters), and any other control character except the newline and the tab becomes `?`, as do the other signs that end a line and a
/// mark that turns the direction of the text. A sequence ends at the end of its line at the latest, so one that is never closed does not take the lines
/// after it.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_sequence(&mut chars, &mut out),
            '\n' | '\t' => out.push(c),
            c if crate::textfmt::is_no_part_of_a_line(c) => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

/// Past the escape character: drops the rest of the sequence. A newline that ends the sequence is kept.
fn skip_sequence(chars: &mut Peekable<Chars<'_>>, out: &mut String) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push(c);
                    break;
                }
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\u{7}' => break,
                    '\u{1b}' => {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                    '\n' => {
                        out.push(c);
                        break;
                    }
                    _ => {}
                }
            }
        }
        Some('\n') | None => {}
        Some(_) => {
            // `ESC c`, `ESC =`, and the forms with intermediate characters (`ESC ( B`)
            while chars.next_if(|c| ('\u{20}'..='\u{2f}').contains(c)).is_some() {}
            chars.next_if(|c| *c != '\n' && *c != '\u{1b}');
        }
    }
}

#[cfg(test)]
#[path = "terminal_test.rs"]
mod tests;
