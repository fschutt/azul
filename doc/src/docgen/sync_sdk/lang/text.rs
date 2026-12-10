//! Small helpers every language printer shares: an indenting writer and the spelling of names.

/// The widest line of an example, in columns. The printers break a longer call or chain.
pub const WIDTH: usize = 100;

/// A buffer of source lines with an indent.
pub struct Code {
    buf: String,
    level: usize,
    unit: &'static str,
}

impl Code {
    /// An empty buffer that indents one level with `unit`.
    pub fn new(unit: &'static str) -> Code {
        Code {
            buf: String::new(),
            level: 0,
            unit,
        }
    }

    /// Adds one line at the current indent. An empty text adds an empty line.
    pub fn line(&mut self, text: &str) {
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
        self.level * self.unit.chars().count() + text.chars().count() <= WIDTH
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
        for p in parts.iter().skip(1) {
            let joined = format!("{cur}{sep}{p}");
            if self.fits(&joined) {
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
