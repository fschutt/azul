//! The marks numbers are written with: `1,234.5` in English, `1.234,5` in German.
//!
//! The calculator itself ([`crate::num`], [`crate::expr`], the history file) knows one way to write
//! a number: a decimal point, groups with commas. What the window shows goes through [`shown`],
//! what the user typed into a field or pasted comes in through [`read`].

/// The two marks of the window's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marks {
    pub decimal: char,
    pub group: char,
}

impl Marks {
    /// The marks of the language of the layout pass (the kit's words).
    #[must_use]
    pub fn now() -> Marks {
        let between = |text: &str| text.chars().find(|c| !c.is_ascii_digit());
        Marks {
            decimal: between(&azul_appkit::l10n::decimal("1.5")).unwrap_or('.'),
            group: between(&azul_appkit::l10n::grouped(1000)).unwrap_or(','),
        }
    }

    /// `text` (an expression, a result, a line of the converter) with the numbers in it written
    /// with these marks. Only a mark after a digit is a number's.
    #[must_use]
    pub fn shown(self, text: &str) -> String {
        let mut after_digit = false;
        text.chars()
            .map(|c| {
                let out = match c {
                    '.' if after_digit => self.decimal,
                    ',' if after_digit => self.group,
                    other => other,
                };
                after_digit = c.is_ascii_digit();
                out
            })
            .collect()
    }

    /// `text` as a person writes numbers in this language, with a decimal point and no groups: what
    /// [`crate::num::Num::parse`] and the paste read. The last of two different marks is the
    /// decimal one, a mark that comes twice groups, and a single one is read as the language
    /// writes it: `3,5` is three and a half everywhere, `1.234` is a thousand in German only.
    #[must_use]
    pub fn read(self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < chars.len() {
            if !chars[i].is_ascii_digit() {
                // `,5` is 0.5 as `.5` is.
                let leads = chars[i] == self.decimal
                    && !(i > 0 && chars[i - 1].is_ascii_digit())
                    && chars.get(i + 1).is_some_and(char::is_ascii_digit);
                out.push(if leads { '.' } else { chars[i] });
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (matches!(chars[i], '.' | ',')
                        && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            let number: String = chars[start..i].iter().collect();
            out.push_str(&self.read_number(&number));
            // The mark at the end of a number being typed: `5,` is `5.`.
            if i + 1 == chars.len() && chars[i] == self.decimal && !number.contains(self.decimal) {
                out.push('.');
                i += 1;
            }
        }
        out
    }

    /// `text` typed with the marks `was`, written with these.
    #[must_use]
    pub fn rewritten(self, text: &str, was: Marks) -> String {
        if self == was {
            text.to_string()
        } else {
            self.shown(&was.read(text))
        }
    }

    /// One number: digits with `.` and `,` between them.
    fn read_number(self, number: &str) -> String {
        let points = number.matches('.').count();
        let commas = number.matches(',').count();
        let decimal = match (points, commas) {
            (0, 0) => None,
            // Both: the last one is the decimal mark (if it comes once).
            (p, c) if p > 0 && c > 0 => {
                let last = if number.rfind('.') > number.rfind(',') { '.' } else { ',' };
                (number.matches(last).count() == 1).then_some(last)
            }
            (1, 0) => (self.decimal == '.' || !groups_once(number, '.')).then_some('.'),
            (0, 1) => (self.decimal == ',' || !groups_once(number, ',')).then_some(','),
            // One mark several times: groups of three, or no number at all (a date), which the
            // calculator refuses by itself.
            _ => {
                let mark = if points > 0 { '.' } else { ',' };
                if number.split(mark).skip(1).any(|group| group.len() != 3) {
                    return number.to_string();
                }
                None
            }
        };
        number
            .chars()
            .filter_map(|c| match c {
                c if Some(c) == decimal => Some('.'),
                '.' | ',' => None,
                digit => Some(digit),
            })
            .collect()
    }
}

/// Whether the one `mark` in `number` can be a group's: one to three digits that do not start with
/// a zero before it, three after it.
fn groups_once(number: &str, mark: char) -> bool {
    number.split_once(mark).is_some_and(|(before, after)| {
        (1..=3).contains(&before.len()) && !before.starts_with('0') && after.len() == 3
    })
}

/// [`Marks::shown`] in the window's language.
#[must_use]
pub fn shown(text: &str) -> String {
    Marks::now().shown(text)
}

/// [`Marks::read`] in the window's language.
#[must_use]
pub fn read(text: &str) -> String {
    Marks::now().read(text)
}

#[cfg(test)]
#[path = "marks_test.rs"]
mod marks_test;
