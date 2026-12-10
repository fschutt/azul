//! Small helpers every language printer shares: an indenting writer and the spelling of names.

/// The widest line of an example, in columns. The printers break a longer call or chain.
pub const WIDTH: usize = 100;

/// A buffer of source lines with an indent.
pub struct Code {
    buf: String,
    level: usize,
    unit: &'static str,
    /// Set for a language where a call may continue on the next line after `(` or `,`: a line that
    /// is too wide is broken at its last call. The flag tells if the last argument ends in a comma.
    wrap: Option<bool>,
}

impl Code {
    /// An empty buffer that indents one level with `unit`.
    pub fn new(unit: &'static str) -> Code {
        Code {
            buf: String::new(),
            level: 0,
            unit,
            wrap: None,
        }
    }

    /// Breaks every line that is wider than `WIDTH` at its last call: the arguments go on one line
    /// below the call or, when they do not fit there, on a line each. `trailing_comma` is true for
    /// a language whose style ends a broken call with a comma.
    pub fn wrapping(mut self, trailing_comma: bool) -> Code {
        self.wrap = Some(trailing_comma);
        self
    }

    /// Adds one line at the current indent. An empty text adds an empty line.
    pub fn line(&mut self, text: &str) {
        if let Some(comma) = self.wrap {
            if !self.fits(text) {
                if let Some((head, args, tail)) = split_call(text) {
                    self.broken_call(&head, &args, &tail, comma);
                    return;
                }
            }
        }
        self.plain_line(text);
    }

    /// `head`, the arguments one level deeper, then `tail`.
    fn broken_call(&mut self, head: &str, args: &[String], tail: &str, comma: bool) {
        self.plain_line(head);
        self.indent();
        let joined = args.join(", ");
        let trailing = if comma { "," } else { "" };
        if self.fits(&format!("{joined}{trailing}")) {
            self.plain_line(&format!("{joined}{trailing}"));
        } else {
            for (i, a) in args.iter().enumerate() {
                let sep = if i + 1 < args.len() || comma { "," } else { "" };
                self.line(&format!("{a}{sep}"));
            }
        }
        self.dedent();
        self.plain_line(tail);
    }

    fn plain_line(&mut self, text: &str) {
        if !text.is_empty() {
            for _ in 0..self.level {
                self.buf.push_str(self.unit);
            }
            self.buf.push_str(text);
        }
        self.buf.push('\n');
    }

    /// True when `text` fits on one line at the current indent.
    pub fn fits(&self, text: &str) -> bool {
        let unit: usize = self.unit.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
        self.level * unit + text.chars().count() <= WIDTH
    }

    /// A call `head(args)tail`. When it does not fit, every argument gets a line of its own.
    pub fn call(&mut self, head: &str, args: &[String], tail: &str) {
        let one = format!("{head}({}){tail}", args.join(", "));
        if self.fits(&one) {
            self.line(&one);
            return;
        }
        self.line(&format!("{head}("));
        self.indent();
        for (i, a) in args.iter().enumerate() {
            let comma = if i + 1 < args.len() { "," } else { "" };
            self.line(&format!("{a}{comma}"));
        }
        self.dedent();
        self.line(&format!("){tail}"));
    }

    /// `head part sep part sep part tail`, filled line by line. `sep` is the operator with its
    /// spaces (` + `). With `lead` the operator starts the next line, without it the operator ends
    /// the line.
    pub fn chain(&mut self, head: &str, parts: &[String], sep: &str, lead: bool, tail: &str) {
        let one = format!("{head}{}{tail}", parts.join(sep));
        if self.fits(&one) {
            self.line(&one);
            return;
        }
        let op = sep.trim();
        let mut lines: Vec<String> = Vec::new();
        let mut cur = format!("{head}{}", parts.first().map_or("", |p| p.as_str()));
        for (i, p) in parts.iter().enumerate().skip(1) {
            let joined = format!("{cur}{sep}{p}");
            let end = if i + 1 == parts.len() {
                tail.to_string()
            } else if lead {
                String::new()
            } else {
                format!(" {op}")
            };
            if self.fits(&format!("{joined}{end}")) {
                cur = joined;
            } else if lead {
                lines.push(cur);
                cur = format!("{op} {p}");
            } else {
                lines.push(format!("{cur} {op}"));
                cur = p.clone();
            }
        }
        cur.push_str(tail);
        lines.push(cur);
        for (i, l) in lines.iter().enumerate() {
            if i == 1 {
                self.indent();
            }
            self.line(l);
        }
        if lines.len() > 1 {
            self.dedent();
        }
    }

    /// Adds an empty line.
    pub fn blank(&mut self) {
        self.buf.push('\n');
    }

    /// One level deeper.
    pub fn indent(&mut self) {
        self.level += 1;
    }

    /// One level back.
    pub fn dedent(&mut self) {
        self.level = self.level.saturating_sub(1);
    }

    /// The finished text, without trailing empty lines.
    pub fn finish(self) -> String {
        let mut s = self.buf;
        while s.ends_with("\n\n") {
            s.pop();
        }
        s
    }
}

/// Splits a line at its last call that has arguments: the text up to and with `(`, the arguments,
/// and the text from `)`. Quotes of a string and brackets nest; a comma is a separator only
/// directly inside the call. None when the line has no such call.
fn split_call(text: &str) -> Option<(String, Vec<String>, String)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut depth = 0usize;
    let mut open: Option<usize> = None;
    let mut commas: Vec<usize> = Vec::new();
    let mut best: Option<(usize, usize, Vec<usize>)> = None;
    for (i, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => {
                if depth == 0 && c == '(' {
                    open = Some(i);
                    commas.clear();
                }
                depth += 1;
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 && c == ')' {
                    if let Some(o) = open.take() {
                        if !text[o + 1..i].trim().is_empty() {
                            best = Some((o, i, commas.clone()));
                        }
                    }
                }
            }
            ',' if depth == 1 && open.is_some() => commas.push(i),
            _ => {}
        }
    }
    let (o, c, commas) = best?;
    let mut args = Vec::new();
    let mut from = o + 1;
    for k in commas {
        args.push(text[from..k].trim().to_string());
        from = k + 1;
    }
    args.push(text[from..c].trim().to_string());
    Some((text[..=o].to_string(), args, text[c..].to_string()))
}

/// `put_file` as `putFile`.
pub fn camel(snake: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in snake.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `put_file` as `PutFile`.
pub fn pascal(snake: &str) -> String {
    let c = camel(snake);
    let mut chars = c.chars();
    match chars.next() {
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
        None => c,
    }
}

/// `SyncClient` as `sync_client`.
pub fn snake(pascal: &str) -> String {
    let mut out = String::new();
    for (i, c) in pascal.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The inside of a double quoted string with C style escapes: `\`, `"` and the line break.
pub fn esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

/// A double quoted string literal with C style escapes. Right for most languages.
pub fn dq(s: &str) -> String {
    format!("\"{}\"", esc(s))
}

/// A single quoted string literal where only `\` and `'` are escaped (Ruby, Lua, Pascal style
/// callers use their own variants).
pub fn sq(s: &str) -> String {
    let mut out = String::from('\'');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}
