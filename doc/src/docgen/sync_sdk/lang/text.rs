//! Small helpers every language printer shares: an indenting writer and the spelling of names.

use crate::docgen::sync_sdk::model::Part;

/// The widest line of an example, in columns. The code box of the page is about 50 characters
/// wide, so a reader does not scroll sideways. The printers break a longer call or chain. A line
/// stays longer only where the language leaves no place to break it.
pub const WIDTH: usize = 56;

/// How a call that is too wide is broken.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrap {
    /// `f(`, the arguments one level deeper on one line, then `)` on a line of its own. When the
    /// arguments do not fit on one line, each gets a line, and the last one ends in a comma when
    /// `comma` is set.
    Hang { comma: bool },
    /// `f(`, one argument on each line with a comma after the last one, then `)`: the style of
    /// prettier, rustfmt, gofmt and zig fmt.
    Vertical,
    /// `f(`, the arguments one level deeper, the closing bracket on the line of the last one.
    Hug,
    /// The arguments stand under the first one, which stays on the line of the call. When the
    /// first argument would start too far to the right, this is [`Wrap::Hug`].
    Align,
}

/// A buffer of source lines with an indent.
pub struct Code {
    buf: String,
    level: usize,
    unit: &'static str,
    /// Set for a language where a call may continue on the next line after `(` or `,`: a line that
    /// is too wide is broken at its last call.
    wrap: Option<Wrap>,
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
    /// below the call or, when they do not fit there, on a line each, and the closing bracket
    /// stands on a line of its own. `trailing_comma` is true for a language whose style ends a
    /// broken call with a comma.
    pub fn wrapping(mut self, trailing_comma: bool) -> Code {
        self.wrap = Some(Wrap::Hang { comma: trailing_comma });
        self
    }

    /// Like [`Code::wrapping`], but every argument of a broken call gets a line, with a comma
    /// after the last one.
    pub fn vertical(mut self) -> Code {
        self.wrap = Some(Wrap::Vertical);
        self
    }

    /// Like [`Code::wrapping`], but the closing bracket stays on the line of the last argument:
    /// the style of Java, C, C++, C# and Pascal.
    pub fn hugging(mut self) -> Code {
        self.wrap = Some(Wrap::Hug);
        self
    }

    /// Like [`Code::hugging`], but the arguments are lined up under the first one when the call
    /// is short: the classical style of C.
    pub fn aligning(mut self) -> Code {
        self.wrap = Some(Wrap::Align);
        self
    }

    /// `lhs rhs` on one line when it fits. Else the right side moves one level deeper, below the
    /// left side, when it fits there on one line. Else the call on the right breaks after its
    /// bracket when the left side and the start of the call fit on one line, and below the left
    /// side when they do not.
    pub fn assign(&mut self, lhs: &str, rhs: &str) {
        let one = format!("{lhs} {rhs}");
        if self.fits(&one) {
            self.plain_line(&one);
            return;
        }
        let below = self.fits_with(self.unit_width(), rhs);
        match split_call(&one) {
            Some((head, _, _)) if !below && self.fits(&head) => self.line(&one),
            _ => {
                self.plain_line(lhs);
                self.indent();
                self.line(rhs);
                self.dedent();
            }
        }
    }

    /// Adds one line at the current indent. An empty text adds an empty line.
    pub fn line(&mut self, text: &str) {
        if let Some(wrap) = self.wrap {
            if !self.fits(text) {
                if let Some((head, args, tail)) = split_call(text) {
                    self.broken_call(&head, &args, &tail, wrap);
                    return;
                }
            }
        }
        self.plain_line(text);
    }

    /// `head`, the arguments one level deeper, then `tail`.
    fn broken_call(&mut self, head: &str, args: &[String], tail: &str, wrap: Wrap) {
        if wrap == Wrap::Align && self.align_args(head, args, tail) {
            return;
        }
        self.plain_line(head);
        self.indent();
        match wrap {
            Wrap::Hang { comma } => {
                let joined = args.join(", ");
                if self.fits(&joined) {
                    self.plain_line(&joined);
                } else {
                    for (i, a) in args.iter().enumerate() {
                        let sep = if i + 1 < args.len() || comma { "," } else { "" };
                        self.line(&format!("{a}{sep}"));
                    }
                }
                self.dedent();
                self.plain_line(tail);
            }
            Wrap::Vertical => {
                for a in args {
                    self.line(&format!("{a},"));
                }
                self.dedent();
                self.plain_line(tail);
            }
            Wrap::Hug | Wrap::Align => {
                let joined = args.join(", ");
                if self.fits(&format!("{joined}{tail}")) {
                    self.plain_line(&format!("{joined}{tail}"));
                } else {
                    for (i, a) in args.iter().enumerate() {
                        let last = i + 1 == args.len();
                        let end = if last { tail.to_string() } else { ",".to_string() };
                        self.line(&format!("{a}{end}"));
                    }
                }
                self.dedent();
            }
        }
    }

    /// Writes a call with its arguments lined up under the first one. False, with nothing
    /// written, when the first argument starts in the right half of the line or a line stays too
    /// wide.
    fn align_args(&mut self, head: &str, args: &[String], tail: &str) -> bool {
        let col = self.level * self.unit_width() + head.chars().count();
        if args.is_empty() || col * 2 > WIDTH {
            return false;
        }
        let pad = " ".repeat(head.chars().count());
        let mut lines: Vec<String> = Vec::new();
        let mut cur = format!("{head}{}", args[0]);
        for (i, a) in args.iter().enumerate().skip(1) {
            let end = if i + 1 == args.len() { tail } else { "," };
            let cand = format!("{cur}, {a}");
            if self.fits(&format!("{cand}{end}")) {
                cur = cand;
            } else {
                lines.push(format!("{cur},"));
                cur = format!("{pad}{a}");
            }
        }
        cur.push_str(tail);
        lines.push(cur);
        if !lines.iter().all(|l| self.fits(l)) {
            return false;
        }
        for l in &lines {
            self.plain_line(l);
        }
        true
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
        self.level * self.unit_width() + text.chars().count() <= WIDTH
    }

    /// A call whose first argument is a format string, `printf("%d", n)` or `println!("{}", n)`.
    /// `fmt` holds the pieces of the format string: C joins neighbouring literals, so a long
    /// string may stand on several lines. On one line when it fits. Else the format string gets
    /// its own lines, and the other arguments share the next line when they fit there. With `hug`
    /// the closing bracket stays on the line of the last argument, else it gets a line of its own.
    /// `comma` puts a comma after the last argument then, as Go needs it.
    pub fn format_call(
        &mut self,
        head: &str,
        fmt: &[String],
        args: &[String],
        tail: &str,
        hug: bool,
        comma: bool,
    ) {
        let mut all = vec![fmt.join(" ")];
        all.extend(args.iter().cloned());
        let one = format!("{head}{}{tail}", all.join(", "));
        if self.fits(&one) {
            self.plain_line(&one);
            return;
        }
        self.plain_line(head);
        self.indent();
        let end = if hug { tail } else if comma { "," } else { "" };
        let after_fmt = if args.is_empty() { end } else { "," };
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for piece in fmt {
            let cand = if cur.is_empty() { piece.clone() } else { format!("{cur} {piece}") };
            if !cur.is_empty() && !self.fits(&format!("{cand}{after_fmt}")) {
                lines.push(std::mem::take(&mut cur));
                cur = piece.clone();
            } else {
                cur = cand;
            }
        }
        lines.push(cur);
        for (i, l) in lines.iter().enumerate() {
            let last = i + 1 == lines.len();
            self.plain_line(&format!("{l}{}", if last { after_fmt } else { "" }));
        }
        if !args.is_empty() {
            let rest = args.join(", ");
            if self.fits(&format!("{rest}{end}")) {
                self.plain_line(&format!("{rest}{end}"));
            } else {
                for (i, a) in args.iter().enumerate() {
                    let last = i + 1 == args.len();
                    let sep = if !last { "," } else { end };
                    self.line(&format!("{a}{sep}"));
                }
            }
        }
        self.dedent();
        if !hug {
            self.plain_line(tail);
        }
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
            } else if op == "," {
                ",".to_string()
            } else {
                format!(" {op}")
            };
            let extra = if lines.is_empty() { 0 } else { self.unit_width() };
            if self.fits_with(extra, &format!("{joined}{end}")) {
                cur = joined;
            } else if lead {
                lines.push(cur);
                cur = format!("{op} {p}");
            } else {
                let glue = if op == "," { String::new() } else { " ".to_string() };
                lines.push(format!("{cur}{glue}{op}"));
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

    /// True when `text` fits on one line `extra` columns deeper than the current indent.
    pub(super) fn fits_with(&self, extra: usize, text: &str) -> bool {
        self.level * self.unit_width() + extra + text.chars().count() <= WIDTH
    }

    /// The columns of one indent level.
    fn unit_width(&self) -> usize {
        self.unit.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
    }

    /// A call that prints one text made of `atoms`: the groups of [`groups`], the text of a line
    /// with its field reads. `join` puts the atoms of one string together: nothing in a language
    /// with interpolation (`print(f"waiting: {status.pending}")`), ` .. ` where the text is an
    /// expression. `quote` turns the atoms of one string into its literal. On one line when it
    /// fits. Else the atoms are cut into strings that each fill a line, and `op` ends every line
    /// but the last: nothing in Python, where neighbouring strings join, ` +` in the languages
    /// with an operator. A head that ends in `(` has its strings one level deeper and `tail` on a
    /// line of its own.
    pub fn text_call(
        &mut self,
        head: &str,
        atoms: &[String],
        join: &str,
        quote: &dyn Fn(&str) -> String,
        op: &str,
        tail: &str,
    ) {
        let one = format!("{head}{}{tail}", quote(&atoms.join(join)));
        if self.fits(&one) {
            self.plain_line(&one);
            return;
        }
        let hang = head.ends_with('(');
        let overhead = quote("").chars().count() + op.chars().count();
        let first_room = if hang {
            WIDTH.saturating_sub((self.level + 1) * self.unit_width())
        } else {
            WIDTH.saturating_sub(self.level * self.unit_width() + head.chars().count())
        };
        let later_room = WIDTH.saturating_sub((self.level + 1) * self.unit_width());
        let mut chunks: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut pieces: Vec<String> = Vec::new();
        for a in atoms {
            if !join.is_empty() && a.chars().count() > later_room.saturating_sub(overhead) {
                pieces.extend(a.split(join).map(str::to_string));
            } else {
                pieces.push(a.clone());
            }
        }
        for a in &pieces {
            let room = if chunks.is_empty() { first_room } else { later_room };
            let cap = room.saturating_sub(overhead);
            let joined = if cur.is_empty() { a.clone() } else { format!("{cur}{join}{a}") };
            if !cur.is_empty() && joined.chars().count() > cap {
                chunks.push(std::mem::take(&mut cur));
                cur = a.clone();
            } else {
                cur = joined;
            }
        }
        if !cur.is_empty() {
            chunks.push(cur);
        }
        if hang {
            self.plain_line(head);
            self.indent();
            for (i, ch) in chunks.iter().enumerate() {
                let end = if i + 1 == chunks.len() { "" } else { op };
                self.plain_line(&format!("{}{end}", quote(ch)));
            }
            self.dedent();
            self.plain_line(tail);
        } else {
            for (i, ch) in chunks.iter().enumerate() {
                let last = i + 1 == chunks.len();
                let text = format!("{}{}", quote(ch), if last { tail } else { op });
                if i == 0 {
                    self.plain_line(&format!("{head}{text}"));
                    self.indent();
                } else {
                    self.plain_line(&text);
                }
            }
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
pub(super) fn split_call(text: &str) -> Option<(String, Vec<String>, String)> {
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

/// The text of a printed line as groups that may stand on a line of their own. A group ends after
/// a field read. A piece of text between two fields is cut after its first `, `, and a piece
/// without one goes to the group before it, so that a line ends after a comma and the next one
/// starts with a word. The text after the last field belongs to the last group. `lit` writes a
/// piece of fixed text and `field` the read of a field (its variable, its name, whether it is a
/// string); `join` puts the pieces of one group together.
pub fn groups(
    parts: &[Part],
    lit: &dyn Fn(&str) -> String,
    field: &dyn Fn(&str, &str, bool) -> String,
    join: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let is_field = |p: Option<&Part>| matches!(p, Some(Part::Str { .. } | Part::Int { .. }));
    for (i, p) in parts.iter().enumerate() {
        match p {
            Part::Lit(t) => {
                let between = i > 0 && is_field(parts.get(i - 1)) && is_field(parts.get(i + 1));
                if between {
                    let (before, after) = match t.find(", ") {
                        Some(pos) => (&t[..pos + 2], &t[pos + 2..]),
                        None => (t.as_str(), ""),
                    };
                    if let Some(last) = out.last_mut() {
                        last.push_str(join);
                        last.push_str(&lit(before));
                    }
                    if !after.is_empty() {
                        cur.push(lit(after));
                    }
                } else {
                    cur.push(lit(t));
                }
            }
            Part::Str { var, field: f } => {
                cur.push(field(var, f, true));
                out.push(std::mem::take(&mut cur).join(join));
            }
            Part::Int { var, field: f } => {
                cur.push(field(var, f, false));
                out.push(std::mem::take(&mut cur).join(join));
            }
        }
    }
    if !cur.is_empty() {
        match out.last_mut() {
            Some(last) => {
                last.push_str(join);
                last.push_str(&cur.join(join));
            }
            None => out.push(cur.join(join)),
        }
    }
    out
}
