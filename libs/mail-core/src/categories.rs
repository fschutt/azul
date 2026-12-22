//! Categories for incoming mail: the chips above the message list (Primary with a person, Social with a chat bubble,
//! Promotions with a megaphone, Updates with a cart, Forums), and why a message is in one.
//!
//! Version 1 is rules a person can read, not a model: a message is put in a category by what it says about itself
//! (a list header, a "bulk" precedence, an automatic sender), by who sent it (a social network, a shop) and by what
//! its subject says (an order, a receipt, a sale). Every verdict comes with its reasons, in words, so the person can
//! see why and correct it. A correction is remembered per sender ([`Learned`]) and wins over the rules next time.
//!
//! # Where a category lives
//!
//! In the message's own file. The category and the tags are two header lines at the top of the `.eml`:
//!
//! ```text
//! X-Azlin-Category: promotions
//! X-Azlin-Tags: garden, invoice 2026
//! ```
//!
//! [`HEADER_CATEGORY`] holds one word of [`Category::word`] (`primary` too: it says the message was looked at and is
//! Primary); [`HEADER_TAGS`] holds the person's tags, comma separated. The file is self-contained: the local store
//! needs no index of categories to be right (a cache of them for the list's speed is only a cache), the headers move
//! with the file when it is moved or copied, and a message that is saved again keeps them. They are written by the
//! classifier on the first look and by the person when they correct it, with [`with_category`] and [`with_tags`], and
//! they never leave this computer: [`strip`] takes them out of what is sent.
//!
//! A server that holds the message gets the category as a keyword too (`azlin.cat.promotions`) where it allows custom
//! keywords (every JMAP server, an IMAP server that says `PERMANENTFLAGS \*`), so that the person's other devices
//! see it ([`keyword_change`]). Reading takes both ([`resolve`]): the header wins on this computer, and the keyword
//! decides for a message that came from the server without a header.
//!
//! No azul types, no network.

use serde::{Deserialize, Serialize};

use crate::rules::Facts;

/// The header that holds a message's category in its own file.
pub const HEADER_CATEGORY: &str = "X-Azlin-Category";
/// The header that holds a message's tags in its own file.
pub const HEADER_TAGS: &str = "X-Azlin-Tags";
/// The most tags of a message, and the longest tag.
pub const MAX_TAGS: usize = 20;
pub const MAX_TAG: usize = 60;
/// The category keyword's start.
pub const KEYWORD_PREFIX: &str = "azlin.cat.";
/// The file of what was learned, in an account's folder.
pub const FILE: &str = "categories.json";
/// The most senders that are remembered.
pub const MAX_LEARNED: usize = 5000;

/// A category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// People writing to you: what the others are not.
    Primary,
    /// Social networks and messengers.
    Social,
    /// Offers, sales and newsletters of shops.
    Promotions,
    /// Automatic notices: orders, receipts, shipping, security alerts, statements, confirmations.
    Updates,
    /// Mailing lists and groups.
    Forums,
}

impl Category {
    /// Every category, in the order of the chips.
    pub const ALL: [Category; 5] = [
        Category::Primary,
        Category::Social,
        Category::Promotions,
        Category::Updates,
        Category::Forums,
    ];

    /// The word of the keyword and of the files.
    pub fn word(self) -> &'static str {
        match self {
            Category::Primary => "primary",
            Category::Social => "social",
            Category::Promotions => "promotions",
            Category::Updates => "updates",
            Category::Forums => "forums",
        }
    }

    /// The keyword that stores the category on a message; none for Primary.
    pub fn keyword(self) -> Option<String> {
        (self != Category::Primary).then(|| format!("{KEYWORD_PREFIX}{}", self.word()))
    }

    /// The category a word (`promotions`) stands for, in any case.
    pub fn of_word(word: &str) -> Option<Category> {
        let word = word.trim().to_ascii_lowercase();
        Category::ALL.into_iter().find(|c| c.word() == word)
    }

    /// The category a keyword stands for.
    pub fn of_keyword(keyword: &str) -> Option<Category> {
        let word = keyword.trim().to_ascii_lowercase();
        let word = word.strip_prefix(KEYWORD_PREFIX)?;
        Category::ALL.into_iter().find(|c| c.word() == word)
    }

    /// The category a message's flags (or keywords) say it is in; Primary when they say none.
    pub fn of_flags(flags: &[String]) -> Category {
        Category::in_flags(flags).unwrap_or(Category::Primary)
    }

    /// The category a message's flags name; `None` when they name none.
    pub fn in_flags(flags: &[String]) -> Option<Category> {
        flags.iter().find_map(|f| Category::of_keyword(f))
    }
}

/// The category the message file says it is in; `None` for a file that says none (not looked at yet).
pub fn category_in(bytes: &[u8]) -> Option<Category> {
    crate::emlheader::get(bytes, HEADER_CATEGORY).and_then(|word| Category::of_word(&word))
}

/// The tags the message file holds, in order, each once.
pub fn tags_in(bytes: &[u8]) -> Vec<String> {
    let Some(value) = crate::emlheader::get(bytes, HEADER_TAGS) else {
        return Vec::new();
    };
    let mut tags: Vec<String> = Vec::new();
    for tag in value.split(',').map(str::trim).filter(|t| valid_tag(t)) {
        if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) && tags.len() < MAX_TAGS {
            tags.push(tag.to_string());
        }
    }
    tags
}

/// Whether `tag` can be a tag: not empty, not long, no comma and no control character.
pub fn valid_tag(tag: &str) -> bool {
    !tag.trim().is_empty() && tag.chars().count() <= MAX_TAG && !tag.chars().any(|c| c == ',' || c.is_control())
}

/// `changed`, when its header still says the same as that of the message as it came: the same sender, the same fields that
/// programs read differently ([`crate::head`]). Else `bytes`. A stranger can write a line of the name of ours and hang
/// something on it that makes his mail doubtful; with the line the warning would go, and for good.
fn unless_it_says_more(bytes: &[u8], changed: Vec<u8>) -> Vec<u8> {
    use crate::head::Head;
    if Head::read(bytes).agrees_with(&Head::read(&changed)) {
        changed
    } else {
        bytes.to_vec()
    }
}

/// The message file with the category header set to `category` and nothing else changed; the file as it came when that
/// would change who it is from ([`category_in`] does not find the category then).
pub fn with_category(bytes: &[u8], category: Category) -> Vec<u8> {
    unless_it_says_more(bytes, crate::emlheader::set(bytes, HEADER_CATEGORY, category.word()))
}

/// The message file without its category header, as [`with_category`] writes it.
pub fn without_category(bytes: &[u8]) -> Vec<u8> {
    unless_it_says_more(bytes, crate::emlheader::remove(bytes, &[HEADER_CATEGORY]))
}

/// The message file with its tags set to `tags` (those that are tags, at most [`MAX_TAGS`], each once); no tag at all
/// takes the header out. The file as it came when that would change who it is from.
pub fn with_tags(bytes: &[u8], tags: &[String]) -> Vec<u8> {
    let mut kept: Vec<String> = Vec::new();
    for tag in tags.iter().map(|t| t.trim()).filter(|t| valid_tag(t)) {
        if !kept.iter().any(|t| t.eq_ignore_ascii_case(tag)) && kept.len() < MAX_TAGS {
            kept.push(tag.to_string());
        }
    }
    let changed = if kept.is_empty() {
        crate::emlheader::remove(bytes, &[HEADER_TAGS])
    } else {
        crate::emlheader::set(bytes, HEADER_TAGS, &kept.join(", "))
    };
    unless_it_says_more(bytes, changed)
}

/// The message file without AzMail's own headers: what is sent (and what is handed to another program) has none.
pub fn strip(bytes: &[u8]) -> Vec<u8> {
    crate::emlheader::remove(bytes, &[HEADER_CATEGORY, HEADER_TAGS])
}

/// Where a message's category was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The message file's own header.
    Header,
    /// A keyword the server keeps (another device set it, or the message came back from the server).
    Keyword,
    /// The rules of this module, now: the file says none and no keyword does.
    Rules,
}

/// A category, from where, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub category: Category,
    pub source: Source,
    pub reasons: Vec<String>,
}

/// The category of a message: its file's header, else the keyword among its flags, else the rules ([`classify`]).
/// The caller writes a result of the rules into the file ([`with_category`]) so that the next look is the header's.
pub fn resolve(bytes: &[u8], flags: &[String], facts: &Facts, learned: &Learned) -> Resolved {
    if let Some(category) = category_in(bytes) {
        return Resolved { category, source: Source::Header, reasons: Vec::new() };
    }
    if let Some(category) = Category::in_flags(flags) {
        return Resolved { category, source: Source::Keyword, reasons: Vec::new() };
    }
    let verdict = classify(facts, learned);
    Resolved { category: verdict.category, source: Source::Rules, reasons: verdict.reasons }
}

/// The keywords to change on a server when a message moves from the category `old` (`None`: it had none) to `new`:
/// the old category's keyword goes, the new one is set; Primary has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeywordChange {
    pub add: Option<String>,
    pub remove: Vec<String>,
}

pub fn keyword_change(old: Option<Category>, new: Category) -> KeywordChange {
    let remove = Category::ALL
        .into_iter()
        .filter(|c| *c != new && (Some(*c) == old || old.is_none()))
        .filter_map(Category::keyword)
        .collect();
    KeywordChange { add: new.keyword(), remove }
}

/// A category and the reasons for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub category: Category,
    /// In words: "has a List-Unsubscribe header". Empty for Primary by default.
    pub reasons: Vec<String>,
}

/// Social networks and messengers: the domain of the sender, or a part of it.
const SOCIAL: &[&str] = &[
    "facebook", "instagram", "twitter", "x.com", "linkedin", "pinterest", "tiktok", "snapchat",
    "reddit", "discord", "mastodon", "whatsapp", "telegram", "xing", "youtube", "meetup", "nextdoor",
];

/// Shops and payment services: the domain of the sender.
const SHOPS: &[&str] = &[
    "amazon", "ebay", "paypal", "etsy", "zalando", "otto.de", "shopify", "stripe", "klarna", "apple.com",
    "aliexpress", "dhl", "ups.com", "fedex", "hermes", "dpd",
];

/// Whether the sender's `domain` is the service `name`: a name with a dot is the domain or one of its parents
/// (`x.com` is `mail.x.com`, not `linux.com`); a name without one is a label of the domain or starts one
/// (`facebook` is `facebookmail.com`, not `notfacebook.com`).
fn domain_matches(domain: &str, name: &str) -> bool {
    if name.contains('.') {
        domain == name || domain.ends_with(&format!(".{name}"))
    } else {
        domain.split('.').any(|label| label.starts_with(name))
    }
}

fn has_any(text: &str, words: &[&str]) -> Option<String> {
    let text = text.to_lowercase();
    words.iter().find(|w| text.contains(*w)).map(|w| (*w).to_string())
}

fn header<'a>(facts: &'a Facts, name: &str) -> Option<&'a str> {
    facts.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// What was learned from the person's corrections: a sender (an address, else its domain) and the category the
/// person put its mail in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learned {
    #[serde(default)]
    pub senders: std::collections::BTreeMap<String, Category>,
}

impl Learned {
    /// The person put mail of `from` (an address) in `category`: next time it goes there by itself. Primary is
    /// learned as well (a person's mail that the rules took for a shop's).
    pub fn teach(&mut self, from: &str, category: Category) {
        let from = from.trim().to_lowercase();
        if from.is_empty() || (self.senders.len() >= MAX_LEARNED && !self.senders.contains_key(&from)) {
            return;
        }
        self.senders.insert(from, category);
    }

    /// The category taught for this sender: its address first, then its domain.
    pub fn of(&self, from: &str) -> Option<Category> {
        let from = from.trim().to_lowercase();
        self.senders
            .get(&from)
            .or_else(|| from.rsplit_once('@').and_then(|(_, domain)| self.senders.get(domain)))
            .copied()
    }
}

/// The category of a message and why.
pub fn classify(facts: &Facts, learned: &Learned) -> Verdict {
    let mut reasons = Vec::new();
    if let Some(category) = learned.of(&facts.from) {
        return Verdict {
            category,
            reasons: vec![String::from("you put mail of this sender in this category before")],
        };
    }
    let domain = facts.from.rsplit_once('@').map_or("", |(_, d)| d);
    let unsubscribe = header(facts, "list-unsubscribe").is_some();
    let bulk = header(facts, "precedence").is_some_and(|p| {
        let p = p.to_lowercase();
        p.contains("bulk") || p.contains("list") || p.contains("junk")
    });
    let list = header(facts, "list-id").is_some();
    let automatic = header(facts, "auto-submitted").is_some_and(|v| !v.eq_ignore_ascii_case("no"))
        || facts.from.starts_with("no-reply@")
        || facts.from.starts_with("noreply@")
        || facts.from.starts_with("donotreply@")
        || facts.from.starts_with("notifications@");

    if let Some(name) = SOCIAL.iter().find(|n| domain_matches(domain, n)) {
        reasons.push(format!("sent by a social network ({name})"));
        return Verdict { category: Category::Social, reasons };
    }
    let order_words = &[
        "your order", "order confirmation", "receipt", "invoice", "your purchase", "payment received",
        "shipping confirmation", "has shipped", "out for delivery", "tracking number", "bestellung", "rechnung",
        "versandbestätigung", "zahlungsbestätigung", "commande",
    ];
    if let Some(word) = has_any(&facts.subject, order_words) {
        reasons.push(format!("the subject says \"{word}\""));
        return Verdict { category: Category::Updates, reasons };
    }
    if let Some(name) = SHOPS.iter().find(|n| domain_matches(domain, n)) {
        if !(unsubscribe || bulk) {
            reasons.push(format!("sent by a shop or a payment service ({name})"));
            return Verdict { category: Category::Updates, reasons };
        }
    }
    let sale_words = &[
        "% off", "sale", "deal", "discount", "offer", "newsletter", "coupon", "free shipping", "angebot", "rabatt",
        "gutschein", "exclusive",
    ];
    if unsubscribe || bulk {
        if unsubscribe {
            reasons.push(String::from("has a List-Unsubscribe header"));
        }
        if bulk {
            reasons.push(String::from("is marked as bulk mail (Precedence)"));
        }
        if let Some(word) = has_any(&facts.subject, sale_words) {
            reasons.push(format!("the subject says \"{word}\""));
            return Verdict { category: Category::Promotions, reasons };
        }
        if list {
            reasons.push(String::from("comes from a mailing list (List-Id)"));
            return Verdict { category: Category::Forums, reasons };
        }
        return Verdict { category: Category::Promotions, reasons };
    }
    if list {
        reasons.push(String::from("comes from a mailing list (List-Id)"));
        return Verdict { category: Category::Forums, reasons };
    }
    if automatic {
        reasons.push(String::from("is sent by a program (no-reply or Auto-Submitted)"));
        return Verdict { category: Category::Updates, reasons };
    }
    Verdict { category: Category::Primary, reasons }
}

/// The counts for the chips: how many of the messages' `categories` each category has, in the order of
/// [`Category::ALL`] (every category is there, with 0 when it has none).
pub fn counts(categories: &[Category]) -> Vec<(Category, usize)> {
    Category::ALL
        .into_iter()
        .map(|c| (c, categories.iter().filter(|x| **x == c).count()))
        .collect()
}

#[cfg(test)]
#[path = "categories_test.rs"]
mod categories_test;
