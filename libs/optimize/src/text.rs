//! Styles, scripts and vector pictures without what a browser never reads: comments and spaces.
//!
//! Nothing is renamed, reordered or written in another way, licences stay, and whatever is not clear leaves the whole file as it is.

/// What came of a text.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Smaller(String),
    /// Nothing in it could go.
    AlreadySmall,
    /// A source map belongs to it, which counts its lines and columns.
    HasMap,
    /// It is written in a way that is not followed here.
    Unclear,
}

/// Comments that stay: licences, and what tools and WordPress read.
fn stays(comment: &str) -> bool {
    comment.starts_with("/*!") || ["@license", "@preserve", "@cc_on", "@copyright", "opyright", "icense", "Theme Name:", "sourceMappingURL", "sourceURL"].iter().any(|word| comment.contains(word))
}

fn result(text: &str, out: Option<Vec<u8>>) -> Text {
    match out.map(String::from_utf8) {
        None | Some(Err(_)) => Text::Unclear,
        Some(Ok(out)) if out.len() < text.len() => Text::Smaller(out),
        Some(Ok(_)) => Text::AlreadySmall,
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// The end of the string that begins with the quote at `at`: behind its closing quote. `None`: it has no end on its line.
fn string_end(bytes: &[u8], at: usize) -> Option<usize> {
    let quote = bytes[at];
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\n' | b'\r' => return None,
            byte if byte == quote => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// What was written last into a style sheet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// `{`, `}`, `;` or the start: no space is needed behind it.
    Tight,
    /// `(`.
    Bracket,
    Other,
}

/// A style sheet with one space where there were several, none beside `{`, `}` and `;`, and no comments.
pub fn css(text: &str) -> Text {
    if text.contains("sourceMappingURL") {
        return Text::HasMap;
    }
    result(text, less_css(text))
}

fn less_css(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let (mut i, mut space, mut parens, mut last) = (0, false, 0usize, Last::Tight);
    while i < bytes.len() {
        let byte = bytes[i];
        if is_space(byte) {
            space = true;
            i += 1;
            continue;
        }
        let comment = if bytes[i..].starts_with(b"/*") { Some(i + 2 + text.get(i + 2..)?.find("*/")? + 2) } else { None };
        if let Some(end) = comment {
            if !stays(text.get(i..end)?) {
                let next = bytes.get(end).copied().unwrap_or(b' ');
                if !space && last == Last::Other && !is_space(next) && !matches!(next, b'{' | b'}' | b';') {
                    // Between two words that touch it a comment parts them without being a space.
                    out.extend_from_slice(b"/**/");
                }
                i = end;
                continue;
            }
        }
        let needless = last != Last::Other || matches!(byte, b'{' | b'}' | b';') || (parens > 0 && byte == b')');
        if space && !needless {
            out.push(b' ');
        }
        space = false;
        if let Some(end) = comment {
            out.extend_from_slice(&bytes[i..end]);
            i = end;
            continue;
        }
        let before = std::mem::replace(&mut last, Last::Other);
        match byte {
            b'"' | b'\'' => {
                let end = string_end(bytes, i)?;
                out.extend_from_slice(&bytes[i..end]);
                i = end;
                continue;
            }
            b'\\' => {
                // `\31 ` is a number with the one space that ends it; a second space is a space.
                let digits = bytes[i + 1..].iter().take(6).take_while(|byte| byte.is_ascii_hexdigit()).count();
                let mut end = i + 1 + digits.max(1);
                if digits > 0 && bytes.get(end).is_some_and(|&next| is_space(next)) {
                    end += if bytes[end..].starts_with(b"\r\n") { 2 } else { 1 };
                }
                out.extend_from_slice(bytes.get(i..end)?);
                i = end;
                continue;
            }
            b'(' => {
                parens += 1;
                last = Last::Bracket;
                let name = out.len().checked_sub(3).map(|from| out[from..].to_ascii_lowercase());
                let inside = text.get(i + 1..)?;
                if name.as_deref() == Some(b"url") && !inside.trim_start().starts_with(['"', '\'']) {
                    // An address without quotes ends at its bracket, whatever stands in it.
                    let end = inside.find(')')?;
                    if inside[..end].contains(['\\', '(', '"', '\'']) {
                        return None;
                    }
                    out.push(b'(');
                    out.extend_from_slice(inside[..end].trim().as_bytes());
                    out.push(b')');
                    parens -= 1;
                    last = Last::Other;
                    i += end + 2;
                    continue;
                }
            }
            b')' => parens = parens.checked_sub(1)?,
            // `;` stands in brackets nowhere but in a string or an address.
            b'{' | b'}' | b';' if parens > 0 => return None,
            b'{' | b';' => last = Last::Tight,
            b'}' => {
                if before == Last::Tight && out.last() == Some(&b';') {
                    out.pop();
                }
                last = Last::Tight;
            }
            // The value of a custom property is text that a script can read: it stays letter by letter.
            b'-' if bytes[i..].starts_with(b"--") && (before == Last::Tight || out.last() == Some(&b'/')) => {
                let end = custom_property(bytes, i)?;
                out.extend_from_slice(&bytes[i..end]);
                i = end;
                continue;
            }
            _ => {}
        }
        out.push(byte);
        i += 1;
    }
    (parens == 0).then_some(out)
}

/// The end of the declaration of a custom property that begins at `at`: the `;` or `}` that ends it.
fn custom_property(bytes: &[u8], at: usize) -> Option<usize> {
    let (mut i, mut deep) = (at, 0usize);
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                i = string_end(bytes, i)?;
                continue;
            }
            b'\\' => i += 1,
            b'/' if bytes[i..].starts_with(b"/*") => {
                i += 2 + bytes[i + 2..].windows(2).position(|pair| pair == b"*/")? + 2;
                continue;
            }
            b'(' | b'[' | b'{' => deep += 1,
            b';' if deep == 0 => return Some(i),
            b'}' if deep == 0 => return Some(i),
            b')' | b']' | b'}' => deep = deep.checked_sub(1)?,
            _ => {}
        }
        i += 1;
    }
    Some(bytes.len())
}

/// What stood before a `/` in a script.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    /// A value: the `/` divides.
    Value,
    /// An operator, a comma, an open bracket, the start: the `/` begins a pattern.
    Nothing,
    /// `)` or `}`: nobody knows without reading the whole program.
    Unclear,
}

/// The words after which a value begins.
static BEFORE_A_VALUE: [&str; 15] = ["return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "else", "do", "instanceof", "yield", "await", "default"];

/// A script without comments, without the space at the ends of its lines and with one space where there were several. The ends of the lines stay:
/// some of them end a statement.
pub fn js(text: &str) -> Text {
    if text.contains("sourceMappingURL") {
        return Text::HasMap;
    }
    result(text, less_js(text))
}

fn less_js(text: &str) -> Option<Vec<u8>> {
    // Comments of the first browsers, functions that read their own text.
    if text.starts_with("#!") || text.contains("<!--") || text.contains("-->") || (text.contains("toString") && text.contains("\\/\\*")) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut before = Before::Nothing;
    let (mut i, mut space, mut line) = (0, false, false);
    // The brackets that are open; `true` is the `${` of a template, whose `}` goes back into the text.
    let mut open: Vec<bool> = Vec::new();
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'\n' || byte == b'\r' {
            line = true;
            i += 1;
            continue;
        }
        if is_space(byte) || byte == 0x0b {
            space = true;
            i += 1;
            continue;
        }
        let comment = if bytes[i..].starts_with(b"//") {
            Some(text.get(i..)?.find(['\n', '\r', '\u{2028}', '\u{2029}']).map_or(bytes.len(), |end| i + end))
        } else if bytes[i..].starts_with(b"/*") {
            Some(i + 2 + text.get(i + 2..)?.find("*/")? + 2)
        } else {
            None
        };
        if let Some(end) = comment {
            let words = text.get(i..end)?;
            if stays(words) {
                if line && !out.is_empty() {
                    out.push(b'\n');
                } else if space {
                    out.push(b' ');
                }
                out.extend_from_slice(words.trim_end().as_bytes());
                (space, line) = (false, words.starts_with("//"));
            } else {
                // A comment over several lines counts as the end of a line, one on a line as a space.
                line |= words.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
                space = true;
            }
            i = end;
            continue;
        }
        if line {
            if !out.is_empty() {
                out.push(b'\n');
            }
        } else if space && !out.is_empty() {
            out.push(b' ');
        }
        (space, line) = (false, false);
        match byte {
            b'"' | b'\'' => {
                let end = js_string_end(bytes, i)?;
                out.extend_from_slice(&bytes[i..end]);
                (i, before) = (end, Before::Value);
            }
            b'`' => {
                let end = template_end(bytes, i + 1)?;
                out.extend_from_slice(&bytes[i..end]);
                if bytes[end - 1] == b'{' {
                    open.push(true);
                    before = Before::Nothing;
                } else {
                    before = Before::Value;
                }
                i = end;
            }
            b'}' if open.last() == Some(&true) => {
                open.pop();
                let end = template_end(bytes, i + 1)?;
                out.extend_from_slice(&bytes[i..end]);
                if bytes[end - 1] == b'{' {
                    open.push(true);
                    before = Before::Nothing;
                } else {
                    before = Before::Value;
                }
                i = end;
            }
            b'/' => {
                let rest = &bytes[i + 1..];
                let line_end = rest.iter().position(|&byte| byte == b'\n' || byte == b'\r').unwrap_or(rest.len());
                if before == Before::Unclear && rest[..line_end].contains(&b'/') {
                    return None;
                }
                if before == Before::Nothing {
                    let end = pattern_end(bytes, i)?;
                    out.extend_from_slice(&bytes[i..end]);
                    (i, before) = (end, Before::Value);
                } else {
                    out.push(byte);
                    (i, before) = (i + 1, Before::Nothing);
                }
            }
            b'(' | b'[' | b'{' => {
                open.push(false);
                out.push(byte);
                (i, before) = (i + 1, Before::Nothing);
            }
            b')' | b'}' | b']' => {
                if open.pop() != Some(false) {
                    return None;
                }
                out.push(byte);
                (i, before) = (i + 1, if byte == b']' { Before::Value } else { Before::Unclear });
            }
            _ if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#' | b'\\') || byte >= 0x80 => {
                let end = bytes[i..].iter().position(|&byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'#' | b'\\') || byte >= 0x80)).map_or(bytes.len(), |len| i + len);
                let word = text.get(i..end)?;
                // Spaces and line ends outside of ASCII.
                if word.contains(|letter: char| letter.is_whitespace() || matches!(letter, '\u{feff}' | '\u{2028}' | '\u{2029}')) {
                    return None;
                }
                // `a.return / b`: behind a point it is a name.
                let name = out.last() == Some(&b'.');
                out.extend_from_slice(word.as_bytes());
                (i, before) = (end, if BEFORE_A_VALUE.contains(&word) && !name { Before::Nothing } else { Before::Value });
            }
            _ => {
                // `a++ / b` divides and `a + /b/` does not.
                let twice = matches!(byte, b'+' | b'-') && out.last() == Some(&byte);
                // `1./2` divides; only behind the three points of a list a pattern may stand.
                let point = byte == b'.' && !out.ends_with(b"..");
                out.push(byte);
                before = if twice {
                    Before::Unclear
                } else if point {
                    Before::Value
                } else {
                    Before::Nothing
                };
                i += 1;
            }
        }
    }
    if !open.is_empty() {
        return None;
    }
    if bytes.last() == Some(&b'\n') {
        out.push(b'\n');
    }
    Some(out)
}

/// As [`string_end`]; a line may end inside behind a `\`.
fn js_string_end(bytes: &[u8], at: usize) -> Option<usize> {
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += if bytes[i + 1..].starts_with(b"\r\n") { 3 } else { 2 },
            b'\n' | b'\r' => return None,
            byte if byte == bytes[at] => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// The end of a piece of a template: behind its closing quote, or behind the `${` that opens a value.
fn template_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => return Some(i + 1),
            b'$' if bytes.get(i + 1) == Some(&b'{') => return Some(i + 2),
            _ => i += 1,
        }
    }
    None
}

/// The end of the pattern that begins at `at`, without its flags.
fn pattern_end(bytes: &[u8], at: usize) -> Option<usize> {
    let (mut i, mut class) = (at + 1, false);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' | b'\r' => return None,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

/// A vector picture without comments, without the notes of the program that drew it and without the space between its tags. One with text,
/// styles, scripts or `xml:space` in it only loses the comments, notes and extra space inside tags.
pub fn svg(text: &str) -> Text {
    result(text, less_svg(text))
}

fn less_svg(text: &str) -> Option<Vec<u8>> {
    if ["<!ENTITY", "<!ATTLIST", "<!ELEMENT"].iter().any(|word| text.contains(word)) || text.contains("<![CDATA[") {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let worded = text.contains("xml:space") || ["text", "style", "script", "foreignobject", "title", "desc"].iter().any(|tag| lower.match_indices(tag).any(|(at, _)| lower[..at].ends_with(['<', ':'])));
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let (between, tag) = rest.split_at(at);
        if worded || !between.trim().is_empty() {
            out.push_str(between);
        }
        if tag.starts_with("<!--") {
            let end = tag.find("-->")? + 3;
            if stays(&tag[..end]) {
                out.push_str(&tag[..end]);
            }
            rest = &tag[end..];
            continue;
        }
        if tag.starts_with("<metadata") {
            let end = tag.find('>')?;
            let end = if tag[..end].ends_with('/') { end + 1 } else { tag.find("</metadata>")? + "</metadata>".len() };
            if tag[..end].contains("icense") {
                out.push_str(&tag[..end]);
            }
            rest = &tag[end..];
            continue;
        }
        let mut quote = None;
        let end = tag.bytes().position(|byte| match (quote, byte) {
            (None, b'>') => true,
            (None, b'"' | b'\'') => {
                quote = Some(byte);
                false
            }
            (Some(open), byte) if open == byte => {
                quote = None;
                false
            }
            _ => false,
        })? + 1;
        // One space between the attributes; what stands in quotes stays.
        let mut inside: Option<char> = None;
        let mut space = false;
        for letter in tag[..end].chars() {
            match inside {
                Some(open) => {
                    out.push(letter);
                    if letter == open {
                        inside = None;
                    }
                }
                None if letter.is_ascii_whitespace() => space = true,
                None => {
                    if space && letter != '>' && letter != '/' {
                        out.push(' ');
                    }
                    space = false;
                    if letter == '"' || letter == '\'' {
                        inside = Some(letter);
                    }
                    out.push(letter);
                }
            }
        }
        rest = &tag[end..];
    }
    if !rest.trim().is_empty() {
        out.push_str(rest);
    }
    Some(out.into_bytes())
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
