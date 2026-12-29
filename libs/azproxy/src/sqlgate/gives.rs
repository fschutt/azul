//! Decides which rows and columns of the database an approved read hands to a visitor's browser.
//!
//! Approving the text of a statement is not enough. WordPress starts with one `SELECT` that returns the title of the site and also the passwords
//! of its plugins, and `SELECT * FROM posts WHERE id = ?` returns a draft when the visitor sends the number of a draft. So the owner approves rules
//! for each table as well, and the server puts them in the place of the table before the database sees the statement:
//!
//! ```text
//! approved    SELECT * FROM posts WHERE id = ?
//! what runs   SELECT * FROM (SELECT `id`, `title` FROM posts WHERE state = 'live') AS posts WHERE id = ?
//! ```
//!
//! The visitor chooses only the value for `?`. Whatever he sends, the database reads live posts and these two columns: a draft cannot be found by
//! its number, counted, or guessed by the order of the rows. A statement that reads a table without rules is refused when it is approved.
//!
//! The PHP in the browser must notice when something was left out. Otherwise it would show "Page not found" for a page with a password. In these
//! cases the server makes the whole page ([`Answer::OnServer`]), and the answer to the browser is the same for all of them:
//!
//! - `rows` of the statement, for example `"one"`: the page needs one row and there is none. The number of a draft and a number that was never
//!   used get the same answer.
//! - `held` of a table: a condition for rows whose existence is public and whose content is not, such as a page with a password.
//! - `named` of a table: each row has a name and a value, as in a table of settings. The rules list the names that are public. For any other name
//!   the browser is told the name and never the value, and when the app asks for that setting the server makes the page. When a value is itself a
//!   list (PHP's `serialize`), the rules can name the entries of it that are public.
//! - `marked` of a table: the column has the word [`HELD`] in the place of each value. The browser gives the page to the server when it finds that
//!   word, or a hash of it, in the finished HTML.
//!
//! The rules are data, written by whoever knows the app. The code has no names of apps in it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    ops::Range,
};

use serde_json::{Map, Value as Json};

use super::{
    normalize::Dialect,
    resultcache::{places, tables_of, Tables},
    settings::is_secret_column,
    tokens::{tokens, Token},
};

/// The most bytes of the rules of one entry.
pub const MOST_BYTES: usize = 256 * 1024;
/// Sent in the place of a secret value that a page may need. Example: WordPress makes the address of the author's picture from the SHA-256 of his
/// e-mail address. The browser gets this word as the address, so the picture's address has the hash of this word in it. host.js searches each
/// finished page for the word, its SHA-256 and its MD5 (`HELD` there), and the server makes a page that has one of them.
pub const HELD: &str = "azlheld0";
/// How deep a value that is a list may be.
const MOST_DEPTH: usize = 64;

/// How many rows the page needs from the statement: with fewer the server makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rows {
    /// The page can show an empty list.
    Any,
    One,
    /// One for each value of the list of the statement.
    Each,
}

/// What of a value goes out.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Whole,
    /// The value is a list: these entries. One that is neither here nor in `unused` holds the value back.
    Entries { give: BTreeSet<String>, unused: BTreeSet<String> },
}

/// The rows of a table with a name and a value in each.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    name: String,
    value: String,
    give: BTreeMap<String, Part>,
    /// Names that are left out without telling the browser, because the page looks the same without them. Example: the list of planned jobs.
    unused: BTreeSet<String>,
    /// The app asks again, for one name, when it misses a setting.
    asks_again: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TableRule {
    name: String,
    columns: Vec<String>,
    /// These columns are always sent as an empty text. For columns that no page shows.
    blank: Vec<String>,
    /// These columns are always sent as [`HELD`]. For columns that a page may show, such as an e-mail address.
    marked: Vec<String>,
    /// The condition for the rows that everybody may read.
    rows: Option<String>,
    /// The condition for rows whose existence is public and whose content is not, such as a page with a password.
    held: Option<String>,
    /// The columns of the `held` rows that are public, such as the title of a page with a password. When a statement is run over held rows, all
    /// other columns are empty. Otherwise a visitor could search for a word and learn from the answer whether the protected text has it.
    known: BTreeSet<String>,
    named: Option<Named>,
}

/// Where the name of a row stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameAt {
    /// In a column of the answer.
    Column,
    /// In the first value of the statement: `SELECT value FROM settings WHERE name = ?`.
    FirstValue,
}

/// What an entry gives, ready to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gives {
    /// As the owner approved it: JSON.
    source: String,
    /// The statement over what everybody may read.
    sql: String,
    /// The same statement with only the secret rows in the place of a table, one text for each table that has such rows. When it finds a row, the
    /// page needs something secret.
    held: Vec<String>,
    /// The same statement with the public and the held rows together, for a list with `LIMIT ?`. Example: ten posts on a page, and the 25th post has
    /// a password. The first page of the list is the same with and without that post, so the browser may make it; the third page is not.
    pages: Option<String>,
    rows: Rows,
    named: Option<(Named, NameAt)>,
}

/// What becomes of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It goes to the page; the names are the ones of the rows that it does not hold.
    Goes { held: Vec<String> },
    /// The server makes the page.
    OnServer,
}

/// The fields of an object, each taken once; what is left at the end is not known.
struct Fields<'a> {
    what: &'a str,
    map: &'a Map<String, Json>,
}

impl<'a> Fields<'a> {
    fn of(value: &'a Json, what: &'a str, known: &[&str]) -> Result<Fields<'a>, String> {
        let map = value.as_object().ok_or_else(|| format!("{what} is no object"))?;
        match map.keys().find(|key| !known.contains(&key.as_str())) {
            Some(key) => Err(format!("{what} has {key:?}, which is not known")),
            None => Ok(Fields { what, map }),
        }
    }

    fn text(&self, name: &str) -> Result<Option<String>, String> {
        match self.map.get(name) {
            None => Ok(None),
            Some(Json::String(text)) if !text.is_empty() => Ok(Some(text.clone())),
            Some(_) => Err(format!("{:?} of {} is no text", name, self.what)),
        }
    }

    fn need(&self, name: &str) -> Result<String, String> {
        self.text(name)?.ok_or_else(|| format!("{} has no {name:?}", self.what))
    }

    fn yes(&self, name: &str) -> Result<bool, String> {
        match self.map.get(name) {
            None => Ok(false),
            Some(Json::Bool(yes)) => Ok(*yes),
            Some(_) => Err(format!("{:?} of {} is neither true nor false", name, self.what)),
        }
    }

    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        let wrong = || format!("{:?} of {} is no list of texts", name, self.what);
        match self.map.get(name) {
            None => Ok(Vec::new()),
            Some(Json::Array(all)) => all.iter().map(|one| one.as_str().map(str::to_string).ok_or_else(wrong)).collect(),
            Some(_) => Err(wrong()),
        }
    }
}

fn is_column(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// A condition of the owner: one expression, which cannot end the parentheses that it stands in. It has no place for a value.
fn condition(text: Option<String>, what: &str) -> Result<Option<String>, String> {
    let Some(text) = text else { return Ok(None) };
    let mut depth = 0i32;
    for token in tokens(&text) {
        match token {
            Token::Open => depth += 1,
            Token::Close => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            break;
        }
    }
    // A quote that is not closed takes the parenthesis after it.
    let closed = tokens(&format!("({text})")).last() == Some(&Token::Close);
    if depth != 0 || !closed || text.contains(['?', ';', '\\', '#', '\0']) || text.contains("--") || text.contains("/*") {
        return Err(format!("the condition {text:?} of {what} is not one expression without ? ; # \\ and comments"));
    }
    Ok(Some(text))
}

impl Part {
    fn read(name: &str, value: &Json) -> Result<Part, String> {
        if value == &Json::Bool(true) {
            return Ok(Part::Whole);
        }
        let fields = Fields::of(value, name, &["give", "unused"])?;
        Ok(Part::Entries { give: fields.texts("give")?.into_iter().collect(), unused: fields.texts("unused")?.into_iter().collect() })
    }
}

impl Named {
    fn read(value: &Json) -> Result<Named, String> {
        let fields = Fields::of(value, "\"named\"", &["name", "value", "give", "unused", "asks_again"])?;
        let give = match fields.map.get("give") {
            Some(Json::Object(give)) => give.iter().map(|(name, part)| Ok((name.clone(), Part::read(name, part)?))).collect::<Result<BTreeMap<_, _>, String>>()?,
            _ => return Err("\"give\" of \"named\" is no object".to_string()),
        };
        let unused: BTreeSet<String> = fields.texts("unused")?.into_iter().collect();
        if let Some(name) = unused.iter().find(|name| give.contains_key(*name)) {
            return Err(format!("{name:?} is given and unused at the same time"));
        }
        Ok(Named { name: fields.need("name")?, value: fields.need("value")?, give, unused, asks_again: fields.yes("asks_again")? })
    }
}

impl TableRule {
    fn read(value: &Json) -> Result<TableRule, String> {
        let fields = Fields::of(value, "a table", &["name", "columns", "blank", "marked", "rows", "held", "known", "named"])?;
        let name = fields.need("name")?;
        let rule = TableRule {
            columns: fields.texts("columns")?,
            blank: fields.texts("blank")?,
            marked: fields.texts("marked")?,
            rows: condition(fields.text("rows")?, &name)?,
            held: condition(fields.text("held")?, &name)?,
            known: fields.texts("known")?.into_iter().collect(),
            named: fields.map.get("named").map(Named::read).transpose()?,
            name,
        };
        let mut all: BTreeSet<String> = BTreeSet::new();
        for column in rule.columns.iter().chain(&rule.blank).chain(&rule.marked) {
            if !is_column(column) || !all.insert(column.to_ascii_lowercase()) {
                return Err(format!("{column:?} of {} is no name of a column, or is there twice", rule.name));
            }
        }
        if rule.columns.is_empty() {
            return Err(format!("{} has no columns", rule.name));
        }
        if let Some(column) = rule.columns.iter().find(|column| is_secret_column(column)) {
            return Err(format!("{column} of {} is a password or a key by its name", rule.name));
        }
        if let Some(column) = rule.known.iter().find(|column| !rule.columns.contains(column)) {
            return Err(format!("{column:?} of {} is known and is none of its columns", rule.name));
        }
        if rule.named.is_some() && rule.held.is_some() || rule.held.is_none() && !rule.known.is_empty() {
            return Err(format!("{} has \"held\" beside \"named\", or \"known\" without \"held\"", rule.name));
        }
        if let Some(named) = &rule.named {
            if !rule.columns.contains(&named.name) || !rule.columns.contains(&named.value) || named.name == named.value {
                return Err(format!("the name and the value of the rows of {} are two of its columns", rule.name));
            }
        }
        Ok(rule)
    }

    /// The names as the database compares them byte for byte: for its own comparison `Key` and `key` can be one name.
    fn is_one_of<'a>(&self, named: &Named, names: impl Iterator<Item = &'a String>, dialect: Dialect) -> String {
        let list: Vec<String> = names.map(|name| name.bytes().fold("X'".to_string(), |mut text, byte| { let _ = write!(text, "{byte:02X}"); text }) + "'").collect();
        if list.is_empty() {
            return "0 = 1".to_string();
        }
        format!("CAST(`{}` AS {}) IN ({})", named.name, if dialect.sqlite { "BLOB" } else { "BINARY" }, list.join(", "))
    }

    fn select(&self, table: &str, shows: &dyn Fn(&str) -> bool, condition: &str) -> String {
        let shown = self.columns.iter().map(|column| if shows(column) { format!("`{column}`") } else { format!("'' AS `{column}`") });
        let marked = self.marked.iter().map(|column| format!("'{HELD}' AS `{column}`"));
        let columns: Vec<String> = shown.chain(self.blank.iter().map(|column| format!("'' AS `{column}`"))).chain(marked).collect();
        format!("SELECT {} FROM {table} WHERE {condition}", columns.join(", "))
    }

    fn rows(&self) -> String {
        self.rows.as_ref().map_or_else(|| "1 = 1".to_string(), |rows| format!("({rows})"))
    }

    /// What everybody may read.
    fn given(&self, table: &str, dialect: Dialect) -> String {
        match &self.named {
            None => self.select(table, &|_| true, &self.rows()),
            Some(named) => self.select(table, &|_| true, &format!("{} AND {}", self.rows(), self.is_one_of(named, named.give.keys(), dialect))),
        }
    }

    /// What is held back; nothing when no row of the table is.
    fn held(&self, table: &str, dialect: Dialect) -> Option<String> {
        match (&self.named, &self.held) {
            // The value stays in the database: only the name is read.
            (Some(named), _) => {
                let known = self.is_one_of(named, named.give.keys().chain(&named.unused), dialect);
                Some(self.select(table, &|column| column != named.value, &format!("{} AND (`{}` IS NULL OR NOT ({known}))", self.rows(), named.name)))
            }
            (None, Some(held)) => Some(self.select(table, &|column| self.known.contains(column), &format!("({held})"))),
            (None, None) => None,
        }
    }

    /// Both, for the tables beside the one that is looked at.
    fn both(&self, table: &str, dialect: Dialect) -> String {
        let held = self.held(table, dialect).map_or_else(String::new, |held| format!(" UNION ALL {held}"));
        format!("{}{held}", self.given(table, dialect))
    }
}

/// Words that follow the name of a table and are no other name for it.
static NO_ALIAS: [&str; 33] = [
    "WHERE", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "NATURAL", "JOIN", "STRAIGHT_JOIN", "ON", "USING", "GROUP", "ORDER", "HAVING", "LIMIT", "OFFSET", "FETCH", "UNION", "INTERSECT", "EXCEPT",
    "WINDOW", "FOR", "LOCK", "FORCE", "USE", "IGNORE", "PARTITION", "SET", "VALUES", "SELECT", "RETURNING", "PROCEDURE", "INDEXED",
];

/// The statement with `with` in the place of each table.
fn instead(template: &str, at: &[(Range<usize>, bool, usize)], with: &dyn Fn(usize, &str) -> String) -> String {
    let (mut out, mut from) = (String::with_capacity(template.len() * 2), 0);
    for (place, has_alias, rule) in at {
        let name = &template[place.clone()];
        out.push_str(&template[from..place.start]);
        out.push('(');
        out.push_str(&with(*rule, name));
        out.push(')');
        if !has_alias {
            out.push_str(" AS ");
            out.push_str(name);
        }
        from = place.end;
    }
    out.push_str(&template[from..]);
    out
}

impl Gives {
    /// The rules `source` for the statement `template`, a text of [`super::normalize::normalize`].
    ///
    /// # Errors
    ///
    /// A sentence for rules that cannot be read, for a table without a rule, and for a statement of which it cannot be said that it reads nothing
    /// else.
    pub fn read(source: &str, template: &str, dialect: Dialect) -> Result<Gives, String> {
        if source.len() > MOST_BYTES {
            return Err(format!("the rules for its rows are over {MOST_BYTES} bytes"));
        }
        let value: Json = serde_json::from_str(source).map_err(|error| format!("the rules for its rows are no JSON: {error}"))?;
        let fields = Fields::of(&value, "the rule", &["tables", "rows"])?;
        let rows = match fields.text("rows")?.as_deref() {
            None | Some("any") => Rows::Any,
            Some("one") => Rows::One,
            Some("each") => Rows::Each,
            Some(other) => return Err(format!("\"rows\" is any, one or each, not {other:?}")),
        };
        let Some(Json::Array(tables)) = fields.map.get("tables") else { return Err("the rule has no \"tables\"".to_string()) };
        let rules = tables.iter().map(TableRule::read).collect::<Result<Vec<_>, _>>()?;

        let read = super::tokens::placed_by_the_gate(template);
        let words: Vec<Token> = read.iter().map(|(token, _)| token.clone()).collect();
        if !super::tokens::verb(&words).eq("SELECT") || words.iter().any(|word| word.is(&["TABLE", "INTO", "HANDLER", "PROCEDURE", "WITH"])) {
            return Err("only a plain SELECT can have rules for its rows".to_string());
        }
        let found = places(&words).ok_or("it cannot be told which tables it reads")?;
        let mut at = Vec::with_capacity(found.len());
        for place in &found {
            if place.is_qualified {
                return Err("it names a table with its database".to_string());
            }
            let range = read[place.at].1.clone();
            let name = template[range.clone()].trim_matches(['`', '"', '[', ']']);
            let rule = rules.iter().position(|rule| rule.name == name).ok_or_else(|| format!("{name} has no rule for its rows"))?;
            let has_alias = match words.get(place.at + 1) {
                Some(Token::Word { quoted: true, .. }) => true,
                Some(next) => next.word().is_some_and(|word| !NO_ALIAS.contains(&word)),
                None => false,
            };
            at.push((range, has_alias, rule));
        }
        let mut used: Vec<usize> = at.iter().map(|(_, _, rule)| *rule).collect();
        used.sort_unstable();
        used.dedup();
        if used.is_empty() || used.len() != rules.len() {
            return Err("it has a rule for a table that it does not read".to_string());
        }
        let named = match rules.iter().find_map(|rule| rule.named.as_ref()) {
            None => None,
            Some(named) if at.len() == 1 => Some((named.clone(), name_at(template, &words, named)?)),
            Some(_) => return Err("a table with a name and a value in each row is read alone".to_string()),
        };
        if rows == Rows::Each && lists(template).iter().filter(|is_list| **is_list).count() != 1 {
            return Err("\"rows\" can be each when the statement has one list of values".to_string());
        }
        // The visitor learns whether a held row matched. So a statement may search held rows by public columns only.
        let shown_first = words.iter().position(|word| word.is(&["FROM"])).unwrap_or(0);
        let used_later = |column: &String| words[shown_first..].iter().any(|word| matches!(word, Token::Word { text, .. } if text.eq_ignore_ascii_case(column)));
        for rule in rules.iter().filter(|rule| rule.held.is_some()) {
            if let Some(column) = rule.columns.iter().find(|column| !rule.known.contains(*column) && used_later(column)) {
                return Err(format!("it looks for rows by {column} of {}, which is not known of the rows that are held back", rule.name));
            }
        }
        let held = used
            .iter()
            .filter(|one| rules[**one].named.is_some() || rules[**one].held.is_some())
            .map(|one| instead(template, &at, &|rule, name| if rule == *one { rules[rule].held(name, dialect).unwrap_or_default() } else { rules[rule].both(name, dialect) }))
            .collect();
        let sql = instead(template, &at, &|rule, name| rules[rule].given(name, dialect));
        let in_pages = counts(template).contains(&Some(Count::Most)) && used.iter().any(|one| rules[*one].held.is_some());
        let pages = in_pages.then(|| instead(template, &at, &|rule, name| rules[rule].both(name, dialect)));
        Ok(Gives { source: source.to_string(), sql, held, pages, rows, named })
    }

    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The statement over what everybody may read.
    #[must_use]
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// The statements that look for secret rows. They are run without the visitor's `LIMIT`, so a secret row on any page of a list is found.
    #[must_use]
    pub fn held(&self) -> &[String] {
        &self.held
    }

    /// The statement over public and held rows together, for a list with `LIMIT ?`.
    #[must_use]
    pub fn pages(&self) -> Option<&str> {
        self.pages.as_deref()
    }

    /// The tables that count for a kept answer: also the ones that only a condition names.
    #[must_use]
    pub fn tables(&self) -> Tables {
        tables_of(&self.sql)
    }

    /// What the statement shows, for the person who approves it.
    #[must_use]
    pub fn shown(&self) -> String {
        let Some((named, _)) = &self.named else { return self.sql.clone() };
        let part = |(name, part): (&String, &Part)| match part {
            Part::Whole => name.clone(),
            Part::Entries { give, .. } => format!("{name} (of its entries: {})", give.iter().cloned().collect::<Vec<_>>().join(", ")),
        };
        format!("the rows with these names: {}", named.give.iter().map(part).collect::<Vec<_>>().join(", "))
    }

    /// Whether what came back is enough for the page: `rows` rows for `asked` different values of its list.
    #[must_use]
    pub fn is_enough(&self, rows: usize, asked: usize) -> bool {
        match self.rows {
            Rows::Any => true,
            Rows::One => rows > 0,
            Rows::Each => rows >= asked,
        }
    }

    /// Whether the rows of the statement have names.
    #[must_use]
    pub fn has_names(&self) -> bool {
        self.named.is_some()
    }

    /// The column with the value of a row and the one with its name, if the statement gives the name.
    #[must_use]
    pub fn columns_of_a_row(&self) -> Option<(&str, Option<&str>)> {
        self.named.as_ref().map(|(named, at)| (named.value.as_str(), (*at == NameAt::Column).then_some(named.name.as_str())))
    }

    /// What goes out of the value of the row `name`; `None`: the row is held back.
    #[must_use]
    pub fn part_of(&self, name: &str, value: &[u8]) -> Option<Vec<u8>> {
        match self.named.as_ref()?.0.give.get(name)? {
            Part::Whole => Some(value.to_vec()),
            Part::Entries { give, unused } => entries_of(value, give, unused),
        }
    }

    /// What becomes of an answer that does not hold the rows with these names.
    #[must_use]
    pub fn without(&self, held: Vec<String>) -> Answer {
        match &self.named {
            _ if held.is_empty() => Answer::Goes { held },
            Some((named, NameAt::Column)) if named.asks_again => Answer::Goes { held },
            _ => Answer::OnServer,
        }
    }
}

/// Where the names of the rows are, in a statement that shows a row as it is: nothing in it is renamed or worked out, and nothing in it but the
/// answer sees a value.
fn name_at(template: &str, words: &[Token], named: &Named) -> Result<NameAt, String> {
    let is = |token: &Token, name: &str| matches!(token, Token::Word { text, .. } if text.eq_ignore_ascii_case(name));
    let from = words.iter().position(|word| word.is(&["FROM"])).ok_or("it reads no table")?;
    let shown = words.get(1..from).unwrap_or_default();
    let values = words.iter().filter(|word| is(word, &named.value)).count();
    if words.iter().filter(|word| word.is(&["SELECT"])).count() != 1 || !words[0].is(&["SELECT"]) {
        return Err("a table with a name and a value in each row is read by one SELECT".to_string());
    }
    let text = template.split_ascii_whitespace().collect::<Vec<_>>().join(" ").to_ascii_uppercase();
    if shown == [Token::Other] && text.starts_with("SELECT * FROM") && values == 0 {
        return Ok(NameAt::Column);
    }
    // `a, b` or `t.a, t.b`: a name after a name would be another name for it.
    let columns: Vec<&[Token]> = shown.split(|token| *token == Token::Comma).collect();
    let last = |column: &&[Token]| match column {
        [one @ Token::Word { .. }] | [Token::Word { .. }, Token::Dot, one @ Token::Word { .. }] => Some((*one).clone()),
        _ => None,
    };
    let names: Option<Vec<Token>> = columns.iter().map(last).collect();
    let names = names.ok_or("it has to show the columns of its rows as they are")?;
    if values != 1 || !names.iter().any(|name| is(name, &named.value)) {
        return Err(format!("it has to show {}, and may use it for nothing else", named.value));
    }
    if names.iter().filter(|name| is(name, &named.name)).count() == 1 {
        return Ok(NameAt::Column);
    }
    // `SELECT value FROM settings WHERE name = ? LIMIT ?`: the name of the row is what was asked for.
    let rest = &words[from + 2..];
    let asks_one = match rest {
        [place, column, Token::Other, Token::Mark] => place.is(&["WHERE"]) && is(column, &named.name),
        [place, column, Token::Other, Token::Mark, limit, Token::Mark] => place.is(&["WHERE"]) && is(column, &named.name) && limit.is(&["LIMIT"]),
        _ => false,
    };
    let equal = text.replace(['`', '"'], "").replace(" = ", "=").contains(&format!("WHERE {}=?", named.name.to_ascii_uppercase()));
    if names.len() == 1 && asks_one && equal {
        return Ok(NameAt::FirstValue);
    }
    Err(format!("it shows no {}, so nobody could tell which rows may go out", named.name))
}

/// For each slot of a template whether it is a list of values: `(?+)`.
#[must_use]
pub fn lists(template: &str) -> Vec<bool> {
    let marks = super::tokens::placed_by_the_gate(template);
    marks.iter().filter(|(token, _)| *token == Token::Mark).map(|(_, at)| template[at.end..].starts_with('+')).collect()
}

/// The statement with a mark for each value: `sizes` says for each slot how many it has, and counts for a list only. The tables with their rules
/// have no mark, so the slots of the approved text and of the one that runs are the same.
#[must_use]
pub fn with_marks(template: &str, sizes: &[usize]) -> String {
    let (mut out, mut from) = (String::with_capacity(template.len()), 0);
    let marks = super::tokens::placed_by_the_gate(template).into_iter().filter(|(token, _)| *token == Token::Mark);
    for ((_, at), size) in marks.zip(sizes) {
        out.push_str(&template[from..at.end]);
        from = at.end;
        if template[from..].starts_with('+') {
            from += 1;
            out.push_str(&", ?".repeat(size.saturating_sub(1)));
        }
    }
    out.push_str(&template[from..]);
    out
}

/// What a slot that counts rows is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// Rows that are left out first.
    Skip,
    Most,
}

/// For each slot of a template whether it counts rows, and how: what is held back is looked for on all pages of a list.
#[must_use]
pub fn counts(template: &str) -> Vec<Option<Count>> {
    let words = tokens(template);
    let mut out = Vec::new();
    for (at, token) in words.iter().enumerate().filter(|(_, token)| **token == Token::Mark) {
        debug_assert_eq!(*token, Token::Mark);
        let before = |back: usize| at.checked_sub(back).and_then(|at| words.get(at));
        let word = |back: usize, names: &[&str]| before(back).is_some_and(|word| word.is(names));
        out.push(if word(1, &["OFFSET"]) {
            Some(Count::Skip)
        } else if word(1, &["LIMIT"]) {
            Some(if words.get(at + 1) == Some(&Token::Comma) { Count::Skip } else { Count::Most })
        } else if before(1) == Some(&Token::Comma) && before(2) == Some(&Token::Mark) && word(3, &["LIMIT"]) || word(1, &["FIRST", "NEXT"]) {
            Some(Count::Most)
        } else {
            None
        });
    }
    out
}

/// The entries `give` of a list as PHP writes it (`serialize`). `None` when the value is no such list, or has an entry that is on neither list.
fn entries_of(value: &[u8], give: &BTreeSet<String>, unused: &BTreeSet<String>) -> Option<Vec<u8>> {
    let mut read = Serialized { bytes: value, at: 0 };
    let count = read.head(b"a:")?;
    let (mut out, mut kept) = (Vec::new(), 0usize);
    for _ in 0..count {
        let from = read.at;
        let key = read.key()?;
        read.skip(MOST_DEPTH)?;
        if give.contains(&key) {
            out.extend_from_slice(&value[from..read.at]);
            kept += 1;
        } else if !unused.contains(&key) {
            return None;
        }
    }
    read.expect(b"}")?;
    (read.at == value.len()).then(|| [format!("a:{kept}:{{").as_bytes(), &out, b"}"].concat())
}

/// A reader of what PHP's `serialize` writes. A reference to another entry (`R:3;`) counts the entries, so nothing can be taken out of such a list.
struct Serialized<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Serialized<'_> {
    fn expect(&mut self, text: &[u8]) -> Option<()> {
        self.bytes[self.at..].starts_with(text).then(|| self.at += text.len())
    }

    /// The text up to `end`, which is used up too.
    fn until(&mut self, end: u8) -> Option<&str> {
        let size = self.bytes[self.at..].iter().take(64).position(|byte| *byte == end)?;
        let text = std::str::from_utf8(&self.bytes[self.at..self.at + size]).ok()?;
        self.at += size + 1;
        Some(text)
    }

    fn count(&mut self, end: u8) -> Option<usize> {
        self.until(end).filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))?.parse().ok()
    }

    /// `a:3:{`: the number of entries.
    fn head(&mut self, kind: &[u8]) -> Option<usize> {
        self.expect(kind)?;
        let count = self.count(b':')?;
        self.expect(b"{")?;
        Some(count)
    }

    /// `3:"abc"`.
    fn text(&mut self) -> Option<Range<usize>> {
        let size = self.count(b':')?;
        self.expect(b"\"")?;
        let end = self.at.checked_add(size).filter(|end| *end < self.bytes.len())?;
        let text = self.at..end;
        self.at = end;
        self.expect(b"\"")?;
        Some(text)
    }

    fn key(&mut self) -> Option<String> {
        if self.expect(b"i:").is_some() {
            return self.until(b';').filter(|text| text.parse::<i64>().is_ok()).map(str::to_string);
        }
        self.expect(b"s:")?;
        let text = self.text()?;
        self.expect(b";")?;
        std::str::from_utf8(&self.bytes[text]).ok().map(str::to_string)
    }

    fn skip(&mut self, depth: usize) -> Option<()> {
        let depth = depth.checked_sub(1)?;
        let kind = *self.bytes.get(self.at)?;
        match kind {
            b'N' => self.expect(b"N;"),
            b'b' | b'i' | b'd' => {
                self.at += 1;
                self.expect(b":")?;
                self.until(b';').map(|_| ())
            }
            b's' => {
                self.expect(b"s:")?;
                self.text()?;
                self.expect(b";")
            }
            b'a' | b'O' => {
                if kind == b'O' {
                    self.expect(b"O:")?;
                    self.text()?;
                    self.expect(b":")?;
                } else {
                    self.expect(b"a:")?;
                }
                let count = self.head(b"")?;
                for _ in 0..count {
                    self.key()?;
                    self.skip(depth)?;
                }
                self.expect(b"}")
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "gives_test.rs"]
mod tests;
