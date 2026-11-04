//! The filings as ELSTER takes them: the UStVA as its XML (`Anmeldungssteuern`, version 2026),
//! the ZM as ELSTER's CSV import (version 3.0), the ELSTER transfer envelope for a direct
//! submission, and the dry run's plausibility checks.
//!
//! The UStVA's XML follows the structure of ELSTER's published samples: the namespace
//! `http://finkonsens.de/elster/elsteranmeldung/ustva/v<year>`, the Kennzahlen as `Kz..`
//! elements in ascending order, the bases in whole euros and the taxes with two decimals, the
//! period as `01`..`12` or `41`..`44`, the 13-digit ELSTER tax number, the manufacturer id in
//! Kz 09. The schema itself (the XSD of the ERiC developer package, behind ELSTER's developer
//! login) was not available: ERiC's validation is the final word, and the first real filing goes
//! through ERiC's check or Mein ELSTER's upload preview first.
//!
//! The envelope (`Elster` / `TransferHeader` version 11) is what ERiC sends; Mein ELSTER's upload
//! takes the `Anmeldungssteuern` part alone. The ZM CSV is ELSTER's "Import von Meldelisten"
//! format 3.0 (UTF-8, two version lines, then the column names).

use serde::Serialize;

use crate::day::{Day, Period};
use crate::money::{self, Cents};
use crate::returns::{Ustva, ZmLine};

/// The UStVA schema of the year the books file for.
pub const USTVA_NAMESPACE: &str = "http://finkonsens.de/elster/elsteranmeldung/ustva/v2026";
pub const USTVA_VERSION: &str = "2026";
/// ELSTER's transfer envelope.
pub const ELSTER_NAMESPACE: &str = "http://www.elster.de/elsterxml/schema/v11";
/// ELSTER's mark of a test submission (accepted, never processed).
pub const TEST_MARK: &str = "700000004";
/// ELSTER's shared test manufacturer id; real filings need the company's own (ERiC refuses the
/// test id for them).
pub const TEST_MANUFACTURER_ID: &str = "74931";
/// The most lines one ZM import takes.
pub const ZM_MAX_LINES: usize = 1500;
/// A UStVA payment that grows or shrinks by more than this factor against the last period, and
/// by more than EUR 100, is worth a second look.
const JUMP_FACTOR: i64 = 3;
const JUMP_FLOOR_CENTS: Cents = 10_000;

/// The company as the filings name it (`finance.toml` `[company]`, kept on the operator's machine
/// only). Business data: the UG's name, its registered address, its tax numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Company {
    pub name: String,
    /// Street and house number.
    pub street: String,
    pub zip: String,
    pub city: String,
    /// The tax number in ELSTER's 13-digit form (the tax office's number first).
    pub tax_number: String,
    /// The VAT ID (USt-IdNr.), for the ZM and the reverse-charge invoices.
    pub vat_id: String,
    /// The business phone and email ELSTER may contact; empty leaves them out.
    pub phone: String,
    pub email: String,
    /// The register court and number (Handelsregister), for the deposit of the statements.
    pub register_court: String,
    pub register_number: String,
}

/// What an envelope carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    Ustva,
    Bilanz,
}

/// How serious a dry run's finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Nothing may be sent.
    Error,
    /// Look before sending.
    Warn,
    /// Worth knowing.
    Info,
}

/// One finding of a dry run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub level: Level,
    pub text: String,
}

/// `s` escaped for XML text and attributes.
#[must_use]
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The UStVA's period code: the month `01`..`12`, or `41`..`44` for a quarter.
#[must_use]
pub fn zeitraum(period: Period) -> Option<String> {
    match period {
        Period::Month(m) => Some(format!("{:02}", m.month)),
        Period::Quarter(q) => Some(format!("4{}", q.q)),
        Period::Year(_) => None,
    }
}

/// Whether `s` is a tax number in ELSTER's 13-digit form.
#[must_use]
pub fn valid_tax_number(s: &str) -> bool {
    s.len() == 13 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `s` looks like an EU VAT ID: two capital letters, then 2 to 12 letters or digits.
#[must_use]
pub fn valid_vat_id(s: &str) -> bool {
    let b = s.as_bytes();
    // 2 letters and 2 to 12 more characters, as `booking::normalize_vat_id` keeps them (Romanian
    // IDs have as few as 2 digits)
    (4..=14).contains(&b.len())
        && b.iter().take(2).all(u8::is_ascii_uppercase)
        && b.iter().skip(2).all(u8::is_ascii_alphanumeric)
}

fn element(name: &str, value: &str) -> String {
    format!("<{name}>{}</{name}>", escape(value))
}

/// The UStVA as ELSTER's XML, created on `created`; `corrected` marks a corrected return
/// (Kz 10). `manufacturer_id` goes into Kz 09.
pub fn ustva_xml(
    u: &Ustva,
    c: &Company,
    manufacturer_id: &str,
    created: Day,
    corrected: bool,
) -> Result<String, String> {
    if !valid_tax_number(&c.tax_number) {
        return Err(format!(
            "{:?} is not a tax number in ELSTER's 13-digit form (finance.toml [company] tax_number)",
            c.tax_number
        ));
    }
    let zr = zeitraum(u.period).ok_or("the UStVA is a month or a quarter")?;
    let year = u.period.first_day().year();
    // (Kennzahl, value) in ascending order; zero values stay out, Kz 83 never does
    let mut kz: Vec<(u32, String)> = vec![(9, manufacturer_id.to_string())];
    if corrected {
        kz.push((10, "1".into()));
    }
    let euros = |e: i64| (e != 0).then(|| e.to_string());
    let cents = |c: Cents| (c != 0).then(|| money::euros(c));
    let mut kz86 = 0;
    for (rate, net, _) in &u.other_rates {
        if *rate == 70 {
            kz86 += *net;
        } else {
            return Err(format!(
                "a German rate of {} has no Kennzahl here",
                money::rate_text(*rate)
            ));
        }
    }
    let optional = [
        (21, euros(u.kz21_euros)),
        (39, cents(u.kz39_cents)),
        (45, euros(u.kz45_euros)),
        (46, euros(u.kz46_euros)),
        (47, cents(u.kz47_cents)),
        (61, cents(u.kz61_cents)),
        (66, cents(u.kz66_cents)),
        (67, cents(u.kz67_cents)),
        (81, euros(u.kz81_euros)),
        (83, Some(money::euros(u.kz83_cents))),
        (84, euros(u.kz84_euros)),
        (85, cents(u.kz85_cents)),
        (86, euros(money::whole_euros(kz86))),
        (89, euros(u.kz89_euros)),
    ];
    kz.extend(optional.into_iter().filter_map(|(n, v)| v.map(|v| (n, v))));
    let fields: String = kz
        .iter()
        .map(|(n, v)| element(&format!("Kz{n:02}"), v))
        .collect();
    let (y, m, dd) = created.ymd();
    let mut supplier = vec![
        element("Name", &c.name),
        element("Strasse", &c.street),
        element("PLZ", &c.zip),
        element("Ort", &c.city),
    ];
    if !c.phone.is_empty() {
        supplier.push(element("Telefon", &c.phone));
    }
    if !c.email.is_empty() {
        supplier.push(element("Email", &c.email));
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <Anmeldungssteuern xmlns=\"{USTVA_NAMESPACE}\" version=\"{USTVA_VERSION}\">\
         <Erstellungsdatum>{y:04}{m:02}{dd:02}</Erstellungsdatum>\
         <DatenLieferant>{}</DatenLieferant>\
         <Steuerfall><Umsatzsteuervoranmeldung><Jahr>{year}</Jahr><Zeitraum>{zr}</Zeitraum>\
         <Steuernummer>{}</Steuernummer>{fields}</Umsatzsteuervoranmeldung></Steuerfall>\
         </Anmeldungssteuern>\n",
        supplier.concat(),
        escape(&c.tax_number),
    ))
}

/// The ELSTER transfer envelope around `payload` (an XML document; its declaration is dropped)
/// for ERiC: addressed to the tax office the tax number names, marked as a test when `test`.
pub fn envelope(
    payload: &str,
    kind: DataKind,
    c: &Company,
    manufacturer_id: &str,
    product_version: &str,
    test: bool,
) -> Result<String, String> {
    if !valid_tax_number(&c.tax_number) {
        return Err(format!(
            "{:?} is not a tax number in ELSTER's 13-digit form",
            c.tax_number
        ));
    }
    let office = c.tax_number.get(0..4).unwrap_or_default();
    let (procedure, data) = match kind {
        DataKind::Ustva => ("ElsterAnmeldung", "UStVA"),
        DataKind::Bilanz => ("ElsterBilanz", "Bilanz"),
    };
    let body = match payload.trim_start().strip_prefix("<?xml") {
        Some(rest) => rest.split_once("?>").map_or(rest, |(_, b)| b).trim(),
        None => payload.trim(),
    };
    let test_mark = if test {
        format!("<Testmerker>{TEST_MARK}</Testmerker>")
    } else {
        String::new()
    };
    let supplier = escape(&c.name);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <Elster xmlns=\"{ELSTER_NAMESPACE}\"><TransferHeader version=\"11\">\
         <Verfahren>{procedure}</Verfahren><DatenArt>{data}</DatenArt><Vorgang>send-Auth</Vorgang>\
         {test_mark}<HerstellerID>{}</HerstellerID><DatenLieferant>{supplier}</DatenLieferant>\
         <Datei><Verschluesselung>CMSEncryptedData</Verschluesselung><Kompression>GZIP</Kompression>\
         <TransportSchluessel/></Datei></TransferHeader><DatenTeil><Nutzdatenblock>\
         <NutzdatenHeader version=\"11\"><NutzdatenTicket>1</NutzdatenTicket>\
         <Empfaenger id=\"F\">{office}</Empfaenger><Hersteller><ProduktName>AzCtl</ProduktName>\
         <ProduktVersion>{}</ProduktVersion></Hersteller></NutzdatenHeader>\
         <Nutzdaten>{body}</Nutzdaten></Nutzdatenblock></DatenTeil></Elster>\n",
        escape(manufacturer_id),
        escape(product_version),
    ))
}

/// `xml` as Mein ELSTER's upload wants it: ISO-8859-15 (Latin-9), the declaration saying so.
/// Latin-9 is Latin-1 with eight places changed (the euro sign among them); a character it lacks
/// becomes `?`.
#[must_use]
pub fn upload_bytes(xml: &str) -> Vec<u8> {
    let body = match xml.strip_prefix("<?xml") {
        Some(rest) => rest.split_once("?>").map_or(rest, |(_, b)| b),
        None => xml,
    };
    let mut out = b"<?xml version=\"1.0\" encoding=\"ISO-8859-15\"?>".to_vec();
    for c in body.chars() {
        let b = match c {
            '\u{20ac}' => 0xa4,
            '\u{160}' => 0xa6,
            '\u{161}' => 0xa8,
            '\u{17d}' => 0xb4,
            '\u{17e}' => 0xb8,
            '\u{152}' => 0xbc,
            '\u{153}' => 0xbd,
            '\u{178}' => 0xbe,
            // the Latin-1 characters Latin-9 replaced
            '\u{a4}' | '\u{a6}' | '\u{a8}' | '\u{b4}' | '\u{b8}' | '\u{bc}' | '\u{bd}'
            | '\u{be}' => b'?',
            c if (c as u32) < 0x100 => c as u32 as u8,
            _ => b'?',
        };
        out.push(b);
    }
    out
}

/// The ZM lines as ELSTER's CSV import 3.0: the buyer's VAT ID, the sum in whole euros, `S` for
/// a service (all our EU business sales are services).
pub fn zm_csv(lines: &[ZmLine]) -> Result<String, String> {
    if lines.len() > ZM_MAX_LINES {
        return Err(format!(
            "{} lines: one ZM import takes at most {ZM_MAX_LINES}",
            lines.len()
        ));
    }
    let mut out = String::from(
        "#v3.0\n#ve3.2.1\nUmsatzsteuer-Identifikationsnummer (USt-IdNr.),Summe (Euro),Art der Leistung\n",
    );
    for l in lines {
        if !valid_vat_id(&l.vat_id) {
            return Err(format!("{:?} is no VAT ID the ZM takes", l.vat_id));
        }
        out.push_str(&format!(
            "{},{},S\n",
            l.vat_id,
            money::whole_euros(l.net_cents)
        ));
    }
    Ok(out)
}

/// The dry run of a UStVA: what stops it, and what deserves a look. `previous` is the return
/// of the period before; `filed` says this period was filed already.
#[must_use]
pub fn ustva_checks(
    u: &Ustva,
    previous: Option<&Ustva>,
    filed: bool,
    today: Day,
    c: &Company,
) -> Vec<Check> {
    let mut out = Vec::new();
    let mut add = |level: Level, text: String| out.push(Check { level, text });
    if !valid_tax_number(&c.tax_number) {
        add(
            Level::Error,
            "no tax number in ELSTER's 13-digit form in finance.toml [company]".into(),
        );
    }
    if today <= u.period.last_day() {
        add(
            Level::Error,
            format!(
                "the period ends on {}: file it afterwards",
                u.period.last_day()
            ),
        );
    }
    if filed {
        add(
            Level::Error,
            "this period was filed already: send it again only as a corrected return (Kz 10)"
                .into(),
        );
    }
    if u.kz67_cents != u.kz47_cents + u.kz85_cents {
        add(
            Level::Warn,
            format!(
                "Kz 67 deducts EUR {} of the EUR {} owed under § 13b (Kz 47 + 85): a business \
                 with full input VAT deducts all of it",
                money::euros(u.kz67_cents),
                money::euros(u.kz47_cents + u.kz85_cents)
            ),
        );
    }
    if u.kz61_cents != u.kz89_tax_cents {
        add(
            Level::Warn,
            "Kz 61 does not deduct the VAT owed on the intra-EU acquisitions (Kz 89)".into(),
        );
    }
    if let Some(p) = previous {
        let (now, before) = (u.kz83_cents, p.kz83_cents);
        let jump = (now - before).abs() > JUMP_FLOOR_CENTS
            && (now.abs() > before.abs() * JUMP_FACTOR || before.abs() > now.abs() * JUMP_FACTOR);
        if jump {
            add(
                Level::Warn,
                format!(
                    "Kz 83 is EUR {} against EUR {} for the last period: check the bookings",
                    money::euros(now),
                    money::euros(before)
                ),
            );
        }
    }
    if u.kz83_cents < 0 {
        add(
            Level::Info,
            "a refund: the tax office may ask for the invoices before paying it".into(),
        );
    }
    if u.entries == 0 && u.kz66_cents == 0 && u.kz46_euros == 0 && u.kz84_euros == 0 {
        add(
            Level::Info,
            "a nil return: it is due all the same (§ 18 (1) UStG)".into(),
        );
    }
    out
}

#[cfg(test)]
#[path = "tests/elster_tests.rs"]
mod tests;
