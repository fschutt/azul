//! The formula of an OpenDocument cell, written the way Excel writes it.
//!
//! `calamine` hands over the formula of an `.ods` cell as the file has it: `of:=SUM([.B2:.B3])`. A reference is in square brackets with a dot
//! in front of the cell (`[.B2]`, `[$Sheet2.A1:.B2]`, `['My sheet'.A1]`), the arguments of a function are separated by `;`, and an array
//! is `{1;2|3;4}`. Excel, and the engine, read `SUM(B2:B3)`, `Sheet2!A1:B2`, `'My sheet'!A1`, a `,` between arguments and `{1,2;3,4}`.
//! A formula that is left as the file has it would be written into the `.xlsx` as text no spreadsheet reads.

/// The formula `raw` of a cell, as the `.xlsx` file writes it (without the `=`). `rename` gives the name a sheet has in that file, which is not
/// always the name it had in the old one (a name with a `/` or one longer than 31 characters is changed). `None` when the formula cannot be
/// written that way (a union or an intersection of references, a reference over several sheets): the cell then keeps its value only.
///
/// A formula of an old Excel file (`SUM(A1:B2)`) and a formula in Excel's own form inside an OpenDocument file (`msoxl:=...`) are not changed.
#[must_use]
pub fn to_excel(raw: &str, rename: &dyn Fn(&str) -> String) -> Option<String> {
    if let Some(rest) = raw.strip_prefix("msoxl:") {
        return Some(rest.trim_start_matches('=').to_string());
    }
    let Some(body) = ["of:", "oooc:", "ooow:"].iter().find_map(|prefix| raw.strip_prefix(prefix)) else {
        return Some(raw.trim_start_matches('=').to_string());
    };
    let chars: Vec<char> = body.strip_prefix('=').unwrap_or(body).chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut at = 0;
    let mut in_array = false;
    while at < chars.len() {
        let c = chars[at];
        match c {
            '"' => {
                // a text: copied as it is, a doubled quote is a quote in it
                out.push('"');
                at += 1;
                loop {
                    let ch = *chars.get(at)?;
                    out.push(ch);
                    at += 1;
                    if ch == '"' {
                        if chars.get(at) == Some(&'"') {
                            out.push('"');
                            at += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
            '[' => {
                let (end, inner) = bracket(&chars, at)?;
                out.push_str(&reference(&inner, rename)?);
                at = end;
            }
            '{' | '}' => {
                in_array = c == '{';
                out.push(c);
                at += 1;
            }
            ';' => {
                out.push(',');
                at += 1;
            }
            '|' if in_array => {
                out.push(';');
                at += 1;
            }
            // the union and the intersection of references have no form in the new file
            '~' | '!' => return None,
            c if c.is_alphabetic() || c == '_' => {
                let start = at;
                while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_' || chars[at] == '.') {
                    at += 1;
                }
                let word: String = chars[start..at].iter().collect();
                out.push_str(word.strip_prefix("COM.MICROSOFT.").unwrap_or(&word));
            }
            _ => {
                out.push(c);
                at += 1;
            }
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// The text inside the brackets that open at `from`, and the place after the closing one. A `]` in a quoted sheet name does not close it.
fn bracket(chars: &[char], from: usize) -> Option<(usize, String)> {
    let mut at = from + 1;
    let mut quoted = false;
    let mut inner = String::new();
    while at < chars.len() {
        let c = chars[at];
        if c == '\'' {
            quoted = !quoted;
        } else if c == ']' && !quoted {
            return Some((at + 1, inner));
        }
        inner.push(c);
        at += 1;
    }
    None
}

/// What stands between two brackets: one cell or two (`.A1:.B2`), each with or without its sheet.
fn reference(inner: &str, rename: &dyn Fn(&str) -> String) -> Option<String> {
    let parts = split_outside_quotes(inner, ':');
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let mut cells = Vec::new();
    let mut sheets = Vec::new();
    for part in &parts {
        let (sheet, cell) = cell_in(part)?;
        if cell.starts_with('#') {
            return Some("#REF!".to_string());
        }
        sheets.push(sheet);
        cells.push(cell);
    }
    // one sheet for the whole range: Excel has no range over two sheets in this form
    let sheet = match (&sheets[0], sheets.get(1)) {
        (first, None | Some(None)) => first.clone(),
        (Some(first), Some(Some(second))) if first == second => Some(first.clone()),
        _ => return None,
    };
    let range = cells.join(":");
    Some(match sheet {
        Some(name) => format!("{}!{range}", quote_sheet(&rename(&name))),
        None => range,
    })
}

/// The sheet (if the part names one) and the cell of `Sheet.A1`, `$Sheet.$A$1`, `'My sheet'.A1`, `.A1`.
fn cell_in(part: &str) -> Option<(Option<String>, String)> {
    let part = part.strip_prefix('$').unwrap_or(part);
    let (sheet, rest) = if let Some(quoted) = part.strip_prefix('\'') {
        let mut name = String::new();
        let mut chars = quoted.char_indices();
        let end = loop {
            let (i, c) = chars.next()?;
            if c == '\'' {
                if quoted[i + 1..].starts_with('\'') {
                    chars.next();
                    name.push('\'');
                } else {
                    break i + 1;
                }
            } else {
                name.push(c);
            }
        };
        (Some(name), quoted[end..].strip_prefix('.')?)
    } else {
        let (name, rest) = part.split_once('.')?;
        ((!name.is_empty()).then(|| name.to_string()), rest)
    };
    let valid = rest.starts_with('#') || (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '$'));
    valid.then(|| (sheet, rest.to_string()))
}

fn split_outside_quotes(text: &str, separator: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        if c == '\'' {
            quoted = !quoted;
        }
        if c == separator && !quoted {
            parts.push(String::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(c);
        }
    }
    parts
}

/// A sheet name as a formula writes it: in quotes unless it is plain letters, digits and underscores that cannot be read as a cell.
fn quote_sheet(name: &str) -> String {
    let plain = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !looks_like_a_cell(name);
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// `A1`, `AB12`, `R1C1`: a name that Excel would read as a reference.
fn looks_like_a_cell(name: &str) -> bool {
    let letters = name.chars().take_while(char::is_ascii_alphabetic).count();
    let rest = &name[letters..];
    let a1 = (1..=3).contains(&letters) && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    let r1c1 = name.len() > 1 && name.starts_with(['R', 'r']) && name[1..].chars().all(|c| c.is_ascii_digit() || c == 'C' || c == 'c');
    a1 || r1c1 || name.eq_ignore_ascii_case("r") || name.eq_ignore_ascii_case("c")
}

#[cfg(test)]
#[path = "ods_formula_test.rs"]
mod ods_formula_test;
