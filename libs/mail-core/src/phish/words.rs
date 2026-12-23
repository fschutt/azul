//! What a mail asks for, by its words, German and English. Words alone never decide: a real bank writes about its sign-in
//! too ([`super::look`] gives them weight only beside a wrong address).

/// What a mail wants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each one is a question of its own
pub struct Asks {
    /// To confirm or enter data, or to sign in.
    pub data: bool,
    /// Something bad happens otherwise: the account is limited, closed, it becomes expensive.
    pub threat: bool,
    /// Within hours or days.
    pub hurry: bool,
    /// A fee, a payment that failed, a refund that waits.
    pub fee: bool,
    /// Gift cards.
    pub voucher: bool,
    /// A transfer.
    pub transfer: bool,
    /// Not the word alone but a request: to buy gift cards, to make a transfer, to change where a salary goes.
    pub asks_for_money: bool,
    /// To pass a sign-in code on.
    pub code: bool,
    /// To call a number.
    pub call: bool,
    /// Another bank account from now on.
    pub new_account: bool,
    /// Money for silence about a film nobody made.
    pub blackmail: bool,
    /// It speaks of the reader's own mailbox: full, locked, its password runs out, mail is held back.
    pub mailbox: bool,
    /// A document or a voice message waits behind a link.
    pub document: bool,
    /// An order, an invoice or a subscription, as a shop writes.
    pub order: bool,
    /// A parcel that waits or cannot be delivered.
    pub parcel: bool,
}

impl Asks {
    /// What a stranger who borrows a company's name wants: data, money, a code, or a reaction out of fear.
    #[must_use]
    pub fn wants_something(self) -> bool {
        self.data
            || self.threat
            || self.fee
            || self.voucher
            || self.transfer
            || self.code
            || self.call
            || self.new_account
            || self.mailbox
            || self.document
            || self.parcel
    }

    /// What nobody does for a friend who writes from a new address without asking back. "Vouchers for the theatre" and "the
    /// transfer has arrived" are no requests.
    #[must_use]
    pub fn wants_money_or_code(self) -> bool {
        self.asks_for_money || self.code
    }
}

/// Text for comparing: small letters, umlauts written out, one space between words, nothing invisible.
#[must_use]
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push(' ');
    for c in text
        .chars()
        .filter(|c| !azlin_lookalike::is_invisible(*c))
        .flat_map(char::to_lowercase)
    {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_alphanumeric() => out.push(c),
            // the end of a sentence stays: "never" in one says nothing about the next
            '.' | '!' | '?' | '\n' => {
                if !out.ends_with(" . ") {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    out.push_str(" . ");
                }
            }
            _ => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
        }
    }
    out.push(' ');
    out
}

static DATA: &[&str] = &[
    "melden sie sich an",
    "melden sie sich jetzt an",
    "melden sie sich hier an",
    "loggen sie sich ein",
    "sign in now",
    "log in now",
    "login now",
    "sign in to your account",
    "log in to your account",
    "daten bestaetigen",
    "daten aktualisieren",
    "daten ueberpruefen",
    "daten verifizieren",
    "daten zu bestaetigen",
    "daten zu aktualisieren",
    "datenabgleich",
    "datenueberpruefung",
    "konto bestaetigen",
    "konto verifizieren",
    "konto aktualisieren",
    "konto entsperren",
    "konto freischalten",
    "konto reaktivieren",
    "konto wiederherstellen",
    "kontodaten",
    "identitaet bestaetigen",
    "identitaet zu bestaetigen",
    "verifizieren sie",
    "verifizierung",
    "bestaetigen sie ihre daten",
    "bestaetigen sie ihre identitaet",
    "bestaetigen sie ihre mobilfunknummer",
    "bestaetigen sie ihre telefonnummer",
    "bestaetigen sie ihr konto",
    "bestaetigen sie bitte ihre",
    "aktualisieren sie ihre",
    "aktualisieren sie ihr",
    "erneut bestaetigen",
    "erneut registrieren",
    "zugangsdaten",
    "aktualisieren sie phototan",
    "phototan aktualisieren",
    "pushtan aktualisieren",
    "neu verknuepfen",
    "zugang wiederherstellen",
    "sicherheitsupdate",
    "sicherheitspruefung",
    "kartendaten",
    "confirm your account",
    "confirm your identity",
    "confirm your details",
    "confirm your information",
    "confirm your data",
    "confirm your password",
    "confirm your card",
    "confirm your payment",
    "verify your",
    "validate your",
    "update your account",
    "update your payment",
    "update your billing",
    "update your information",
    "update your details",
    "sign in to confirm",
    "sign in to review",
    "log in to confirm",
    "login to confirm",
    "restore access",
    "restore your",
    "unlock your",
    "reactivate your",
    "account verification",
    "re activate",
    "re verify",
    "security update",
];

static THREAT: &[&str] = &[
    "on hold",
    "vorlaeufig gesperrt",
    "eingeschraenkt",
    "gesperrt",
    "sperrung",
    "wird geschlossen",
    "geschlossen werden",
    "wird deaktiviert",
    "deaktiviert werden",
    "deaktivierung",
    "ungewoehnliche aktivitaet",
    "ungewoehnliche aktivitaeten",
    "verdaechtige",
    "ungewoehnliche anmeldung",
    "unbefugt",
    "rechtliche schritte",
    "letzte mahnung",
    "bussgeld",
    "zugriff verlieren",
    "verlieren sie den zugriff",
    "zugang verlieren",
    "suspended",
    "been limited",
    "is limited",
    "restricted",
    "will be closed",
    "will be terminated",
    "will be deactivated",
    "will be deleted",
    "been locked",
    "is locked",
    "been disabled",
    "unusual activity",
    "unusual sign in",
    "suspicious activity",
    "suspicious sign in",
    "unauthorized",
    "unauthorised",
    "legal action",
    "lose access",
    "permanently",
];

static HURRY: &[&str] = &[
    "innerhalb von 24",
    "innerhalb von 48",
    "innerhalb von 72",
    "innerhalb 24",
    "innerhalb 48",
    "innerhalb der naechsten",
    "binnen 24",
    "binnen 48",
    "umgehend",
    "unverzueglich",
    "letzte erinnerung",
    "laeuft heute ab",
    "laeuft morgen ab",
    "noch heute",
    "within 24",
    "within 48",
    "within 72",
    "within the next",
    "immediately",
    "as soon as possible",
    "final notice",
    "final reminder",
    "expires today",
    "expires soon",
    "last warning",
    "urgent",
    "dringend",
];

static FEE: &[&str] = &[
    "rueckerstattung",
    "erstattung wartet",
    "steuererstattung",
    "gutschrift wartet",
    "zahlung fehlgeschlagen",
    "zahlung ist fehlgeschlagen",
    "zahlung konnte nicht",
    "zahlungsmethode aktualisieren",
    "zahlungsmethode ist abgelaufen",
    "zahlungsdaten",
    "zollgebuehr",
    "zollgebuehren",
    "versandgebuehr",
    "nachgebuehr",
    "zustellgebuehr",
    "offene gebuehr",
    "bearbeitungsgebuehr",
    "payment failed",
    "payment was declined",
    "payment declined",
    "payment method",
    "could not process your payment",
    "couldn t process your payment",
    "customs fee",
    "delivery fee",
    "shipping fee",
    "redelivery fee",
    "pending refund",
    "your refund",
    "tax refund",
    "claim your",
];

static VOUCHER: &[&str] = &[
    "gutscheinkarte",
    "gutscheinkarten",
    "geschenkkarte",
    "geschenkkarten",
    "gutscheincodes",
    "apple karte",
    "apple karten",
    "google play karte",
    "google play karten",
    "steam karte",
    "steam karten",
    "paysafecard",
    "gift card",
    "gift cards",
    "giftcard",
    "giftcards",
    "itunes card",
    "itunes cards",
    "steam card",
    "steam cards",
    "amazon gutscheine",
    "gutscheine kaufen",
    "gutscheine besorgen",
    "gutscheine fuer",
];

static TRANSFER: &[&str] = &[
    "ueberweisung taetigen",
    "ueberweisung vornehmen",
    "ueberweisung veranlassen",
    "ueberweisung ausfuehren",
    "ueberweisung durchfuehren",
    "echtzeitueberweisung",
    "sofortueberweisung ausfuehren",
    "ueberweisen sie",
    "geld ueberweisen",
    "betrag ueberweisen",
    "eine ueberweisung",
    "kannst du ueberweisen",
    "koennen sie ueberweisen",
    "wire transfer",
    "bank transfer",
    "make a transfer",
    "make a payment",
    "process a payment",
    "send the money",
    "transfer the money",
    "transfer the amount",
];

/// A request with the verb in it.
static MONEY_REQUEST: &[&str] = &[
    "kannst du ueberweisen",
    "koennen sie ueberweisen",
    "koenntest du ueberweisen",
    "koennten sie ueberweisen",
    "bitte ueberweisen sie",
    "bitte ueberweise",
    "ueberweisung taetigen",
    "ueberweisung vornehmen",
    "ueberweisung veranlassen",
    "ueberweisung ausfuehren",
    "ueberweisung durchfuehren",
    "echtzeitueberweisung ausfuehren",
    "ueberweisen sie den betrag",
    "ueberweisen sie bitte",
    "make a transfer",
    "make a payment",
    "make a wire transfer",
    "send a wire transfer",
    "process a payment",
    "process a wire",
    "send the money",
    "transfer the money",
    "transfer the amount",
    "need a transfer",
    "need a wire transfer",
    "need you to transfer",
    "use my new bank account",
    "use my new account",
    "update my direct deposit",
    "change my direct deposit",
    "update my bank",
    "change my bank details",
    "mein neues gehaltskonto",
    "gehalt auf ein anderes konto",
    "gehaltskonto aendern",
    "meine bankverbindung aendern",
];
/// To buy, in one sentence with gift cards.
static BUY: &[&str] = &[
    "kaufen",
    "kauf",
    "kaufe",
    "besorgen",
    "besorg",
    "besorge",
    "besorgst",
    "buy",
    "purchase",
    "get me",
    "get some",
    "pick up",
    "pick some up",
];
/// What everybody needs and fetches: only directly before them ("I need five gift cards").
static NEED: &[&str] = &[
    "brauche",
    "brauchen",
    "benoetige",
    "benoetigen",
    "holen",
    "hol",
    "need",
    "get",
    "send",
];

/// Whether somebody is to buy gift cards. "Thanks for the gift cards. Do you need anything?" asks for none.
fn buys_vouchers(text: &str) -> bool {
    text.split(" . ").take(MOST_SENTENCES).any(|sentence| {
        let sentence = format!(" {} ", near(sentence, 4 * AROUND, false).trim());
        VOUCHER
            .iter()
            .filter_map(|voucher| sentence.find(&format!(" {voucher} ")))
            .any(|at| {
                any(&sentence, BUY)
                    || sentence[..at]
                        .split_whitespace()
                        .rev()
                        .take(3)
                        .any(|word| NEED.contains(&word))
            })
    })
}

static NEW_ACCOUNT: &[&str] = &[
    "neue bankverbindung",
    "neuen bankverbindung",
    "neue kontoverbindung",
    "neuen kontoverbindung",
    "neues konto",
    "neue iban",
    "neue bankdaten",
    "geaenderte bankverbindung",
    "geaenderte kontoverbindung",
    "bankverbindung geaendert",
    "bankverbindung hat sich geaendert",
    "kontoverbindung hat sich geaendert",
    "gehaltskonto",
    "gehalt auf ein anderes konto",
    "new bank details",
    "new bank account",
    "new banking details",
    "updated bank details",
    "changed bank details",
    "changed our bank",
    "bank details have changed",
    "new account details",
    "new iban",
    "direct deposit",
];

/// Requests to pass a code on. "Never share this code" is the opposite, so a "never" before it in the sentence ends it.
static CODE: &[&str] = &[
    "senden sie uns den code",
    "schicken sie uns den code",
    "senden sie mir den code",
    "schicken sie mir den code",
    "schick mir den code",
    "sende mir den code",
    "nennen sie uns den code",
    "nennen sie den code",
    "teilen sie uns den code",
    "teilen sie mir den code",
    "geben sie den code weiter",
    "leiten sie den code weiter",
    "antworten sie mit dem code",
    "code an uns",
    "send me the code",
    "send us the code",
    "send the code to",
    "reply with the code",
    "tell me the code",
    "tell us the code",
    "give me the code",
    "give us the code",
    "share the code",
    "share this code",
    "share your code",
    "forward the code",
    "forward me the code",
    "text me the code",
];
static NEVER: &[&str] = &[
    " nie ",
    " niemals ",
    " nicht ",
    " keinem ",
    " niemandem ",
    " never ",
    " not ",
    " don t ",
    " nobody ",
    " no one ",
    " anyone ",
];

static CALL: &[&str] = &[
    "dial",
    "waehlen sie",
    "is charged",
    "has been charged",
    "will be charged",
    "rufen sie uns an",
    "rufen sie sofort",
    "rufen sie umgehend",
    "rufen sie bitte",
    "rufen sie unter",
    "zum stornieren rufen",
    "um zu stornieren",
    "call us",
    "call our",
    "please call",
    "call now",
    "to cancel call",
    "call immediately",
    "call the number",
    "toll free",
    "help line",
    "helpline",
    "support number",
    "customer care",
    "customer support",
    "billing department",
    "contact our support at",
    "contact us at",
    "reach us at",
];

static MAILBOX: &[&str] = &[
    "postfach ist voll",
    "postfach voll",
    "postfach ist fast voll",
    "postfach wird",
    "postfachspeicher",
    "passwort laeuft ab",
    "passwort laeuft heute ab",
    "kennwort laeuft ab",
    "passwort ist abgelaufen",
    "passwort laeuft in",
    "passwort beibehalten",
    "aktuelles passwort behalten",
    "nicht zugestellte nachrichten",
    "zurueckgehaltene nachrichten",
    "zurueckgehaltene e mails",
    "ausstehende nachrichten",
    "e mail konto wird",
    "ihr e mail konto",
    "e mails werden zurueckgehalten",
    "mailbox is full",
    "mailbox full",
    "mailbox is almost full",
    "mailbox storage",
    "storage exceeded",
    "storage is full",
    "inbox is reaching",
    "inbox is full",
    "exceeded its quota",
    "quota exceeded",
    "password expires",
    "password expiry",
    "password will expire",
    "password is expiring",
    "password has expired",
    "password is set to expire",
    "password reminder",
    "password renewal",
    "password expiration",
    "password notification",
    "login credentials",
    "mailbox issue",
    "mailbox access",
    "mailbox quota",
    "mailbox failure",
    "messages notification",
    "held messages",
    "emails cannot be sent",
    "outdated version",
    "password requires",
    "keep current password",
    "keep same password",
    "keep my password",
    "confirm password",
    "undelivered emails",
    "undelivered mails",
    "undelivered messages",
    "undelivered e mails",
    "messages pending",
    "pending messages",
    "pending emails",
    "pending mails",
    "incoming messages",
    "incoming mails",
    "incoming emails",
    "messages on hold",
    "email deactivation",
    "e mail deactivation",
    "deactivation request",
    "email expiry",
    "email account",
    "update your mailbox",
    "your mailbox",
    "webmail",
    "mail server notification",
    "mail delivery failed",
    "delivery failed",
    "email password",
    "account password",
];

static DOCUMENT: &[&str] = &[
    "dokument fuer sie",
    "dokument wurde fuer sie",
    "dokument wurde mit ihnen geteilt",
    "dokument zur unterschrift",
    "dokument unterschreiben",
    "datei fuer sie freigegeben",
    "datei wurde mit ihnen geteilt",
    "neue sprachnachricht",
    "neues dokument",
    "document for your review",
    "document for review",
    "document ready",
    "document is ready",
    "shared a document",
    "shared a file",
    "document has been shared",
    "file has been shared",
    "document was shared",
    "review and sign",
    "sent you a document",
    "sent you a file",
    "new document",
    "received some files",
    "voice message",
    "voicemail",
    "voice mail",
    "missed call",
    "missed phone call",
    "review document",
    "view document",
    "documents ready",
];

static ORDER: &[&str] = &[
    "bestellbestaetigung",
    "auftragsbestaetigung",
    "ihre bestellung",
    "ihr abonnement",
    "abonnement verlaengert",
    "wird automatisch verlaengert",
    "order confirmation",
    "your order",
    "thank you for your order",
    "thank you for your purchase",
    "purchase confirmation",
    "your subscription",
    "subscription renewal",
    "has been renewed",
    "will be renewed",
    "auto renewal",
    "auto renew",
    "renewal confirmation",
    "payment receipt",
    "invoice number",
    "payment confirmation",
    "payment completed",
];

static PARCEL: &[&str] = &[
    "ihr paket",
    "ihre sendung",
    "sendung wartet",
    "zustellung fehlgeschlagen",
    "zustellung nicht moeglich",
    "zustelltermin",
    "neuer liefertermin",
    "your parcel",
    "your package",
    "package missing",
    "parcel on hold",
    "shipment notification",
    "delivery information",
    "reschedule delivery",
    "schedule your delivery",
    "delivery attempt",
    "missed you",
];

/// What a blackmailer demands; a newsletter about coins and cameras does not.
static PAY_UP: &[&str] = &[
    "zahle",
    "zahlen sie",
    "bezahlen sie",
    "ueberweise mir",
    "sende mir",
    "senden sie",
    "schicke mir",
    "pay me",
    "pay the",
    "send me",
    "send bitcoin",
    "send btc",
    "send exactly",
    "transfer the",
    "you have to pay",
    "you must pay",
    "ihre kontakte",
    "deine kontakte",
    "your contacts",
];

/// The address of a purse: 26 to 62 letters and digits that begin like one of Bitcoin's.
fn has_wallet(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            (26..=62).contains(&word.len())
                && (word.starts_with("bc1") || word.starts_with('1') || word.starts_with('3'))
                && word.bytes().any(|b| b.is_ascii_digit())
                && word.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

static COIN: &[&str] = &[" bitcoin", " btc ", " litecoin", " monero", " usdt "];
static FILM: &[&str] = &[
    "webcam",
    "ihre kamera",
    "deine kamera",
    "deiner kamera",
    "ihrer kamera",
    "your camera",
    "aufgezeichnet",
    "aufgenommen",
    "recorded you",
    "recording of you",
    "video of you",
    "video von ihnen",
    "video von dir",
    "pornograf",
    "pornograph",
    "adult site",
    "adult website",
    "erwachsenenseite",
];

fn any(text: &str, list: &[&str]) -> bool {
    list.iter().any(|phrase| {
        // whole words: a phrase begins and ends at a space; the long ones may go on ("kontodaten" in "kontodatenabgleich" is not meant)
        text.match_indices(phrase)
            .any(|(at, _)| text[..at].ends_with(' ') && text[at + phrase.len()..].starts_with(' '))
    })
}

/// How far around a request a "never" is looked for, in bytes, and how many requests of one phrase are looked at: a text made
/// of nothing else must not take long.
const AROUND: usize = 300;
const MOST_REQUESTS: usize = 100;
const MOST_SENTENCES: usize = 5_000;

fn code(text: &str) -> bool {
    CODE.iter().any(|phrase| {
        text.match_indices(phrase)
            .take(MOST_REQUESTS)
            .any(|(at, _)| {
                // the sentence: "never" stands before the request, "nobody" behind it
                let before = near(&text[..at], AROUND, true)
                    .rsplit(" . ")
                    .next()
                    .unwrap_or("");
                let behind = near(&text[at + phrase.len()..], AROUND, false)
                    .split(" . ")
                    .next()
                    .unwrap_or("");
                !NEVER.iter().any(|never| {
                    format!(" {before} ").contains(never) || format!(" {behind} ").contains(never)
                })
            })
    })
}

/// The last or the first `most` bytes of a text, cut between two letters.
fn near(text: &str, most: usize, from_end: bool) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut cut = if from_end { text.len() - most } else { most };
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    if from_end {
        &text[cut..]
    } else {
        &text[..cut]
    }
}

/// Whether a telephone number stands in the text: eight digits or more, with what people write between them.
pub(super) fn has_number(text: &str) -> bool {
    let mut digits = 0;
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits += 1;
            if digits >= 8 {
                return true;
            }
        } else if !matches!(c, ' ' | '-' | '/' | '(' | ')' | '.' | '+' | '\u{a0}') {
            digits = 0;
        }
    }
    false
}

/// What the text of a mail asks for. `text` is the subject and what the sender wrote, without what they quote.
#[must_use]
pub fn asks(text: &str) -> Asks {
    let words = plain(text);
    let film = |list: &[&str]| list.iter().any(|w| words.contains(w));
    Asks {
        data: any(&words, DATA),
        threat: any(&words, THREAT),
        hurry: any(&words, HURRY),
        fee: any(&words, FEE),
        voucher: any(&words, VOUCHER),
        transfer: any(&words, TRANSFER),
        asks_for_money: any(&words, MONEY_REQUEST) || buys_vouchers(&words),
        code: code(&words),
        call: any(&words, CALL) && has_number(text),
        new_account: any(&words, NEW_ACCOUNT),
        blackmail: film(COIN) && film(FILM) && (any(&words, PAY_UP) || has_wallet(text)),
        mailbox: any(&words, MAILBOX),
        document: any(&words, DOCUMENT),
        order: any(&words, ORDER),
        parcel: any(&words, PARCEL),
    }
}

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;
