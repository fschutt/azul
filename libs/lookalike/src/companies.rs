//! The companies whose names are borrowed most often, with the domains they really use.
//!
//! An own list, made on 22 December 2026 from published reports: the archive of the Verbraucherzentrale's Phishing-Radar for
//! 2026, the BSI's report on IT security in Germany 2026, the APWG's report for the third quarter of 2026, Check Point's
//! ranking of imitated brands for the same quarter, and Cisco Talos on call-back phishing (2025). Every domain was looked up
//! in the public DNS that day: name servers and mail servers like those of the company's site, or a site known for long.
//!
//! A domain that is missing here is NOT false for that reason: big companies send mail from domains nobody has heard of.
//! Whoever warns because of a name needs a second sign.

use crate::{
    host::{is_invisible, plain_letters, Host},
    picture,
    words::{self, Wanted},
};

/// How a company's name behaves inside other names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A name nobody else has: PayPal, Commerzbank.
    Own,
    /// Hundreds of firms with domains of their own share the name: Sparkasse, Volksbank, AOK.
    Group,
    /// Also an everyday word, a surname or a place, but most people think of the company: Apple, ELSTER.
    Everyday,
    /// A word or an abbreviation with a life of its own: Zoll, UPS, ING, Norton. Only its domains count.
    Common,
}

/// A company whose name is borrowed.
#[derive(Debug, PartialEq, Eq)]
pub struct Company {
    /// The name as a person knows it.
    pub name: &'static str,
    /// The address a warning names as the real one.
    pub site: &'static str,
    /// Other ways the name is written in front of an address.
    pub also: &'static [&'static str],
    /// Further domains it uses. Where strangers get a name or a mailbox from it is not here (`amazonaws.com`,
    /// `sharepoint.com`; `gmail.com`: see [`FREE_MAIL`]).
    pub domains: &'static [&'static str],
    /// Honest names that are one typing error away.
    pub not: &'static [&'static str],
    pub kind: Kind,
}

const fn company(
    name: &'static str,
    site: &'static str,
    also: &'static [&'static str],
    domains: &'static [&'static str],
    not: &'static [&'static str],
    kind: Kind,
) -> Company {
    Company {
        name,
        site,
        also,
        domains,
        not,
        kind,
    }
}

use Kind::{Common, Everyday, Group, Own};

/// The list. The order says nothing.
#[rustfmt::skip]
pub static COMPANIES: &[Company] = &[
    // money
    company("PayPal", "paypal.com", &[], &["paypal.de", "paypal.co", "paypal.me", "paypal-communication.com", "paypal-community.com", "paypal-prepaid.com", "paypalobjects.com"], &["paypay", "papal"], Own),
    company("Klarna", "klarna.com", &[], &["klarna.de", "klarna.se", "klarna.net"], &["klara", "karna"], Own),
    company("Commerzbank", "commerzbank.de", &[], &["commerzbank.com"], &[], Own),
    company("comdirect", "comdirect.de", &["comdirect bank"], &[], &[], Own),
    company("Consorsbank", "consorsbank.de", &["Consors", "Consors Finanz"], &["bnpparibas.com", "consorsfinanz.de"], &[], Own),
    company("easybank", "easybank.de", &[], &["easybank.at", "bawag.at", "bawag.com"], &["eastbank"], Own),
    company("Postbank", "postbank.de", &[], &["deutsche-bank.de", "db.com"], &["potbank"], Own),
    company("Deutsche Bank", "deutsche-bank.de", &[], &["db.com", "postbank.de", "norisbank.de"], &[], Own),
    company("norisbank", "norisbank.de", &[], &["db.com", "deutsche-bank.de"], &[], Own),
    company("Targobank", "targobank.de", &[], &["targobank.com"], &[], Own),
    company("N26", "n26.com", &["N26 Bank"], &["n26.de"], &[], Own),
    company("DKB", "dkb.de", &["Deutsche Kreditbank"], &[], &[], Own),
    company("ING", "ing.de", &["ING-DiBa", "ING Bank"], &["ing.com", "ing-diba.de"], &[], Common),
    company("Santander", "santander.de", &["Santander Consumer Bank"], &["santander.com", "santander.com.co", "santanderconsumer.de"], &[], Own),
    company("Hanseatic Bank", "hanseaticbank.de", &[], &[], &[], Own),
    company("Advanzia", "advanzia.com", &["Advanzia Bank"], &["gebuhrenfrei.com"], &[], Own),
    company("Barclays", "barclays.de", &["Barclaycard"], &["barclays.co.uk", "barclays.com", "barclaycard.de"], &["barclay"], Own),
    company("Trade Republic", "traderepublic.com", &[], &[], &[], Own),
    company("apoBank", "apobank.de", &["Deutsche Apotheker- und Ärztebank"], &[], &[], Own),
    company("American Express", "americanexpress.com", &["Amex"], &["americanexpress.de", "aexp.com"], &[], Own),
    company("Mastercard", "mastercard.com", &[], &["mastercard.de"], &["mastercare", "mastercars"], Own),
    company("Coinbase", "coinbase.com", &[], &[], &[], Own),
    company("Sparkasse", "sparkasse.de", &["Sparkassen", "Ihre Sparkasse"], &["sparkasse.at", "sparkasse.it"], &["sparkassen"], Group),
    company("Volksbank", "vr.de", &["Volksbanken Raiffeisenbanken", "Volksbank Raiffeisenbank", "Raiffeisenbank", "VR Bank", "VR-Banking", "Volksbanken"], &["volksbank.de", "volksbank.at", "raiffeisen.at", "bvr.de"], &["volksbanken"], Group),
    // state and insurance
    company("ELSTER", "elster.de", &["Mein ELSTER", "ELSTER Finanzamt", "ELSTER Portal"], &[], &["ester", "elsner", "eister"], Everyday),
    company("Deutsche Rentenversicherung", "deutsche-rentenversicherung.de", &["Rentenversicherung"], &["drv-bund.de"], &[], Group),
    company("Bundeszentralamt für Steuern", "bzst.de", &["BZSt"], &["bund.de"], &[], Own),
    company("AOK", "aok.de", &["AOK Gesundheitskasse", "AOK Die Gesundheitskasse"], &["aok-verlag.de"], &[], Group),
    company("Rundfunkbeitrag", "rundfunkbeitrag.de", &["ARD ZDF Deutschlandradio Beitragsservice", "Beitragsservice"], &["beitragsservice.de"], &[], Own),
    company("Zoll", "zoll.de", &[], &["zoll-portal.de", "bund.de"], &[], Common),
    // parcels
    company("DHL", "dhl.de", &["DHL Paket", "DHL Express"], &["dhl.com", "dhl.at", "dhl-news.com", "dpdhl.com", "deutschepost.de"], &[], Own),
    company("Deutsche Post", "deutschepost.de", &[], &["dhl.de", "dhl.com", "dpdhl.com"], &[], Own),
    company("DPD", "dpd.de", &[], &["dpd.com", "dpd.at", "dpdgroup.com"], &[], Own),
    company("Hermes", "myhermes.de", &["Hermes Paket", "Hermes Germany"], &["hermesworld.com"], &[], Common),
    company("GLS", "gls-group.com", &["GLS Paket"], &["gls-group.eu", "gls-group.net", "gls-pakete.de"], &["glsbank"], Common),
    company("UPS", "ups.com", &["United Parcel Service"], &[], &[], Common),
    company("FedEx", "fedex.com", &[], &[], &[], Own),
    // streaming and shops
    company("Netflix", "netflix.com", &[], &["netflix.de", "netflix.net"], &[], Own),
    company("Disney+", "disneyplus.com", &["Disney Plus", "Disney"], &["disney.com", "disneyaccount.com", "disney.de"], &[], Own),
    company("Spotify", "spotify.com", &["Spotify Premium"], &["spotifymail.com"], &["spotifly"], Own),
    company("Amazon", "amazon.de", &["Amazon Prime", "Prime Video"], &["amazon.com", "amazon.co.uk", "amazon.fr", "amazon.it", "amazon.es", "amazon.nl", "amazon.at", "amazon.pl", "amazon.se", "amazon.ca", "amazon.co.jp", "amazon.eu", "primevideo.com", "audible.de"], &["amazone", "amazona", "amazonas", "amazin"], Own),
    company("eBay", "ebay.de", &[], &["ebay.com", "ebay.at", "ebay.ch", "ebay.co.uk", "ebay.fr", "ebay.it", "ebay.es"], &[], Own),
    company("Kleinanzeigen", "kleinanzeigen.de", &["eBay Kleinanzeigen"], &["ebay-kleinanzeigen.de"], &["kleinanzeige", "kleinanzeiger"], Everyday),
    company("CHECK24", "check24.de", &[], &[], &[], Own),
    company("Booking.com", "booking.com", &[], &[], &["looking", "cooking", "boking"], Common),
    company("ADAC", "adac.de", &[], &[], &[], Own),
    // programs, mail, networks
    company("Microsoft", "microsoft.com", &["Microsoft 365", "Office 365", "Outlook", "Microsoft Outlook", "Microsoft Teams", "OneDrive", "SharePoint"], &["microsoft.de", "onedrive.com", "1drv.ms", "teams.com", "microsoftonline.com", "office.com", "office365.com", "microsoft365.com", "windows.com", "xbox.com", "skype.com"], &["macrosoft", "microsort"], Own),
    company("Apple", "apple.com", &["Apple ID", "iCloud", "iTunes"], &["apple.de", "apple.co", "itunes.com"], &["appel", "apples", "ample", "aple"], Everyday),
    company("Google", "google.com", &["Google Drive", "Gmail", "YouTube"], &["google.de", "google.at", "google.ch", "google.fr", "google.co.uk", "google.com.co", "google.cm", "google-analytics.com", "youtube.com", "youtu.be"], &["goggle", "goole", "googles"], Own),
    company("LinkedIn", "linkedin.com", &[], &[], &[], Own),
    company("Dropbox", "dropbox.com", &[], &["dropboxmail.com"], &[], Own),
    company("WeTransfer", "wetransfer.com", &[], &["we.tl"], &[], Own),
    company("MetaMask", "metamask.io", &[], &[], &[], Own),
    company("DocuSign", "docusign.com", &[], &["docusign.net"], &[], Own),
    company("Adobe", "adobe.com", &["Adobe Sign", "Acrobat Sign"], &["adobesign.com", "echosign.com"], &["adobes"], Common),
    company("WhatsApp", "whatsapp.com", &[], &["facebookmail.com", "meta.com"], &[], Own),
    company("Facebook", "facebook.com", &["Meta"], &["facebook.de", "fb.com", "facebookmail.com", "meta.com", "instagram.com"], &[], Own),
    company("Instagram", "instagram.com", &[], &["facebookmail.com", "meta.com"], &[], Own),
    company("Norton", "norton.com", &["NortonLifeLock", "Norton LifeLock"], &["nortonlifelock.com"], &[], Common),
    company("McAfee", "mcafee.com", &[], &[], &[], Own),
    company("Geek Squad", "geeksquad.com", &[], &["bestbuy.com"], &[], Own),
    company("Telekom", "telekom.de", &["Deutsche Telekom", "T-Online"], &["telekom.com", "telekom-dienste.de"], &["telecom", "telkom"], Everyday),
    company("WEB.DE", "web.de", &[], &[], &[], Own),
    company("GMX", "gmx.net", &["GMX Mail"], &["gmx.de", "gmx.at", "gmx.ch", "gmx.com"], &[], Own),
];

/// Where everybody can have a mailbox: an address there says nothing about who writes. The providers' own notes come from
/// other names (`mailings.web.de`), but some also from these.
#[rustfmt::skip]
pub static FREE_MAIL: &[&str] = &[
    "gmail.com", "googlemail.com", "outlook.com", "outlook.de", "outlook.at", "hotmail.com", "hotmail.de", "hotmail.at", "hotmail.fr", "live.com", "live.de", "live.at", "msn.com", "yahoo.com", "yahoo.de", "yahoo.fr",
    "yahoo.co.uk", "ymail.com", "aol.com", "aol.de", "icloud.com", "me.com", "mac.com", "web.de", "gmx.de", "gmx.net", "gmx.at", "gmx.ch", "gmx.com", "t-online.de", "magenta.de", "freenet.de", "arcor.de", "vodafonemail.de", "o2mail.de",
    "online.de", "mail.de", "email.de", "posteo.de", "mailbox.org", "proton.me", "protonmail.com", "tutanota.com", "tutanota.de", "tuta.com", "mail.com", "mail.ru", "yandex.com", "zoho.com", "bluewin.ch",
];

/// Words a company puts beside its name in front of an address. They do not make it somebody else.
#[rustfmt::skip]
static BESIDE: &[&str] = &[
    "service", "services", "kundenservice", "kundendienst", "kundenbetreuung", "kundensupport", "kundencenter", "kundenkonto", "customer", "customers", "care", "support", "team", "info", "news", "newsletter", "marketplace", "deutschland", "germany",
    "austria", "schweiz", "online", "onlinebanking", "banking", "bank", "security", "sicherheit", "sicherheitsteam", "sicherheitscenter", "sicherheitsabteilung", "center", "zentrale", "abteilung", "the", "inc", "gmbh", "ag", "eg", "se", "kg", "ltd",
    "noreply", "no", "reply", "konto", "account", "accounts", "benachrichtigung", "benachrichtigungen", "notification", "notifications", "mitteilung", "hinweis", "wichtig", "alert", "alerts", "ihr", "ihre", "mein", "meine", "your", "my", "von", "from",
    "de", "com", "rechnung", "rechnungen", "billing", "zahlung", "zahlungen", "payment", "payments", "helpdesk", "portal", "app", "login", "abo", "premium", "paket", "pakete", "paketzustellung", "zustellung", "sendung", "sendungsverfolgung", "s", "pushtan",
    "phototan", "verification", "verifizierung", "international", "global", "express", "notice", "mail", "document", "documents", "files", "file",
];

/// `text` without signs and spaces, in the letters an eye reads.
fn exactly(text: &str) -> String {
    let words: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    words::picture_of(&plain_letters(&words))
        .split_whitespace()
        .collect()
}

/// The same, with an i for every l: a capital I looks like an l, and nobody can tell which was meant.
fn joined(text: &str) -> String {
    exactly(text).replace('l', "i")
}

/// Whether `text` is nothing but words of [`BESIDE`], joined.
fn only_beside(text: &str, words: &[String]) -> bool {
    // the places in the text that a row of words reaches
    let mut reached = vec![false; text.len() + 1];
    reached[0] = true;
    for at in 0..text.len() {
        if reached[at] && text.is_char_boundary(at) {
            for word in words {
                if text[at..].starts_with(word.as_str()) {
                    reached[at + word.len()] = true;
                }
            }
        }
    }
    reached[text.len()]
}

/// The company a sender's shown name claims to be: the name of one of [`COMPANIES`], alone or with words like "Service",
/// "Kundenservice", "Support". "Anna from the PayPal community" is a person and no claim. The letters are read as an eye reads
/// them, so `PayPaI`, `Arnazon` and a Cyrillic `а` do not help.
#[must_use]
pub fn claimed(shown: &str) -> Option<&'static Company> {
    /// A longer name is a sentence.
    const MOST: usize = 80;
    let text = joined(shown);
    if text.is_empty() || text.chars().count() > MOST {
        return None;
    }
    let exact_text = exactly(shown);
    let beside: Vec<String> = BESIDE.iter().map(|w| joined(w)).collect();
    let exact_beside: Vec<String> = BESIDE.iter().map(|w| exactly(w)).collect();
    let mut best: Option<(&'static Company, usize)> = None;
    for company in COMPANIES {
        for name in std::iter::once(&company.name).chain(company.also) {
            let (wanted, exact) = (joined(name), exactly(name));
            if name.chars().count() <= 3 && !has_in_capitals(shown, name) {
                continue;
            }
            // Eister is a surname, and no ELSTER: only a name nobody else has is read with an i for an l
            let (text, beside, wanted) = if company.kind == Kind::Own {
                (&text, &beside, wanted)
            } else {
                (&exact_text, &exact_beside, exact)
            };
            // "GLS Bank" is another firm
            if company.not.iter().map(|not| exactly(not)).any(|not| {
                not.len() > wanted.len()
                    && not.contains(&wanted)
                    && !exactly(name).contains(&not)
                    && text.contains(&not)
            }) {
                continue;
            }
            let hit = text.match_indices(wanted.as_str()).any(|(at, _)| {
                only_beside(&text[..at], beside) && only_beside(&text[at + wanted.len()..], beside)
            });
            if hit && best.is_none_or(|(_, len)| wanted.len() > len) {
                best = Some((company, wanted.len()));
            }
        }
    }
    best.map(|(company, _)| company)
}

/// Three letters are a title or a syllable too ("Ing. Meier"): they count in capitals only, as the company writes them, in
/// whatever alphabet they were typed.
fn has_in_capitals(shown: &str, name: &str) -> bool {
    let shown: String = shown.chars().filter(|c| !is_invisible(*c)).collect();
    let wanted = picture::letters(name);
    shown.split(|c: char| !c.is_alphanumeric()).any(|word| {
        word.chars().all(|c| !c.is_lowercase()) && picture::letters(&plain_letters(word)) == wanted
    })
}

impl Company {
    /// Whether `host` is one of the company's domains or lies below one.
    #[must_use]
    pub fn owns(&self, host: &str) -> bool {
        Host::parse(host).is_some_and(|host| self.owns_host(&host))
    }

    pub(crate) fn owns_host(&self, host: &Host) -> bool {
        std::iter::once(&self.site)
            .chain(self.domains)
            .any(|domain| host.is_below(domain))
    }

    /// Whether `host` may well be the company's although the list does not have it: its own name with another ending, the
    /// name as one word of a longer one, or, for a group, a name its members use (`ksk-example.de`). Not when the name
    /// speaks of signing in: that is how strangers write it.
    #[must_use]
    pub fn may_own(&self, host: &str) -> bool {
        let Some(host) = Host::parse(host) else {
            return false;
        };
        if self.owns_host(&host) {
            return true;
        }
        let Some(label) = host.own_label() else {
            return false;
        };
        if host.hosted || host.odd || !label.is_ascii() {
            return false;
        }
        let own = self.label();
        let words: Vec<&str> = label.split('-').collect();
        let named = label == own
            || words.contains(&own)
            || (own.contains('-') && label.contains(own))
            || (own.len() >= 6 && label.contains(own));
        let parts = words::parts(&host);
        let tricky =
            words::beside(&host, &parts, &self.wanted(), &words::Lists::default()) == Some(true);
        (named && !tricky) || self.is_member(&host)
    }

    /// For a group: a name its members use (`ksk-example.de`).
    pub(crate) fn is_member(&self, host: &Host) -> bool {
        let Some(label) = host.own_label() else {
            return false;
        };
        let starts: &[&str] = match (self.kind, self.name) {
            (Kind::Group, "Sparkasse") => &[
                "sparkasse",
                "spk",
                "ksk",
                "kreissparkasse",
                "stadtsparkasse",
                "haspa",
                "sska",
                "s-",
            ],
            (Kind::Group, "Volksbank") => &[
                "volksbank",
                "vb-",
                "vbank",
                "vr",
                "rb-",
                "rbk",
                "raiba",
                "raiffeisen",
                "genobank",
                "sparda",
                "psd",
            ],
            (Kind::Group, "Deutsche Rentenversicherung") => {
                &["drv", "deutsche-rentenversicherung", "rentenversicherung"]
            }
            (Kind::Group, _) => &["aok"],
            _ => &[],
        };
        host.ending() == "de" && !host.odd && starts.iter().any(|s| label.starts_with(s))
    }

    /// The word its names in the network are made with: `paypal`.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self.name {
            // the site is not called like the company
            "Volksbank" => "volksbank",
            "Hermes" => "hermes",
            "GLS" => "gls",
            "WEB.DE" => "webde",
            _ => self.site.split('.').next().unwrap_or(self.site),
        }
    }

    /// A network or shop that firms name parts of their own sites after.
    pub(crate) fn is_channel(&self) -> bool {
        [
            "Google",
            "Amazon",
            "eBay",
            "Facebook",
            "Instagram",
            "LinkedIn",
            "Microsoft",
            "WhatsApp",
        ]
        .contains(&self.name)
    }

    /// The ending of its site, without what stands behind a second dot.
    pub(crate) fn ending(&self) -> &'static str {
        self.site.split('.').nth(1).unwrap_or("")
    }

    /// Whether one of its domains has this ending.
    pub(crate) fn has_ending(&self, ending: &str) -> bool {
        std::iter::once(&self.site)
            .chain(self.domains)
            .any(|d| d.split_once('.').is_some_and(|(_, e)| e == ending))
    }

    /// Whether a label is the name nobody else has: `paypal`, `sparkasse`, but not `office`, `meta` or `db`.
    pub(crate) fn is_rare(&self, label: &str) -> bool {
        matches!(self.kind, Kind::Own | Kind::Group)
            && (label == self.label()
                || label.replace('-', "") == self.name.to_lowercase().replace([' ', '-', '+'], ""))
    }

    /// What is looked for among other words.
    pub(crate) fn wanted(&self) -> Wanted {
        // a word that is a product or half a name says too little: "meta", "disney" is long enough
        let names = || {
            std::iter::once(self.label())
                .chain(std::iter::once(self.name))
                .chain(self.also.iter().copied())
        };
        let plain = |name: &str| {
            name.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        };
        let mut all: Vec<String> = names()
            .map(plain)
            .filter(|n| n.len() >= 5 || *n == plain(self.label()))
            .collect();
        all.sort();
        all.dedup();
        let main = [plain(self.label()), plain(self.name)];
        Wanted {
            kind: self.kind,
            names: all.iter().map(|n| words::picture_of(n)).collect(),
            typed: all.iter().map(|n| picture::letters(n)).collect(),
            main: main.iter().map(|n| words::picture_of(n)).collect(),
            not: self.not.iter().map(|n| words::picture_of(n)).collect(),
            fees: ["DHL", "DPD", "Deutsche Post", "FedEx"].contains(&self.name),
        }
    }
}

/// The company whose site or other domain this is.
#[must_use]
pub fn of(domain: &str) -> Option<&'static Company> {
    let host = Host::parse(domain)?;
    COMPANIES
        .iter()
        .find(|c| host.is_below(c.site))
        .or_else(|| COMPANIES.iter().find(|c| c.owns_host(&host)))
}

/// Whether everybody can have a mailbox at this domain.
#[must_use]
pub fn is_free_mail(host: &str) -> bool {
    Host::parse(host).is_some_and(|host| !host.odd && FREE_MAIL.contains(&host.text().as_str()))
}

#[cfg(test)]
#[path = "companies_test.rs"]
mod companies_test;
