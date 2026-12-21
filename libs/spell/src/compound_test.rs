use crate::{
    testkit::{expect, german, tiny},
    Verdict,
};

/// German compounds that are right.
static RIGHT: &[&str] = &[
    "Haustür", "Haustürschlüssel", "Haustürschloss", "Arbeitszeit", "Arbeitstag", "Arbeitsamt", "Arbeitsvertrag", "Arbeitsplatz",
    "Arbeitsplatzlampe", "Zeitungsladen", "Zeitungsleser", "Tageszeitung", "Blumenvase", "Blumenladen", "Gartentür", "Gartenhaus",
    "Gartenhaustür", "Gartenstuhl", "Tischlampe", "Küchentisch", "Küchenschrank", "Küchenschranktür", "Frauenarzt", "Frauenschuh",
    "Kinderwagen", "Kinderzimmer", "Kinderzimmertür", "Kindergartenplatz", "Straßenbahn", "Straßenbahnfahrt", "Straßenlampe",
    "Bahnhofshalle", "Bahnhofsuhr", "Hoftür", "Vorstandszimmer", "Hallentür", "Wohnungstür", "Wohnungstürschlüssel",
    "Vertragspartner", "Vertragsprüfung", "Sicherheitsgurt", "Sicherheitsschuh", "Sicherheitsprüfung", "Versicherungsgesellschaft",
    "Lebensversicherung", "Lebensversicherungsgesellschaft", "Lebensversicherungsvertrag", "Lebensmittel", "Lebensmittelladen",
    "Autowerkstatt", "Autotür", "Autoschlüssel", "Donaudampfschiff", "Donaudampfschiffsfahrtsgesellschaft",
    "Donaudampfschiffsfahrtsgesellschaftskapitän", "Computerspiel", "Computerspielladen", "Spielplatz", "Fußball", "Fußballplatz",
    "Fußballspiel", "Bücherregal", "Bücherschrank", "Buchhandel", "Buchladen", "Handschuh", "Handelsschiff", "Handelsvertrag",
    "Wintermantel", "Winterjacke", "Regenschirm", "Regenjacke", "Regenwasser", "Wasserflasche", "Flaschenöffner", "Eierkorb",
    "Öltank", "Tankstelle", "Dorfkirche", "Kirchenuhr", "Turmuhr", "Uhrmacher", "Geburtstagsgeschenk", "Geschenkpapier",
    "Geburtstagsgeschenkpapier", "Papierkorb", "Mülleimer", "Abfalleimer", "Abfallwirtschaft", "Wirtschaftsprüfer",
    "Wirtschaftsprüfung", "Angsthase", "Fuchsbau", "Baumeister", "Schulhof", "Schullehrer", "Schulzimmer", "Schulbuch",
    "Lehrerzimmer", "Bettdecke", "Bettwäsche", "Nachthemd", "Nachttisch", "Nachttischlampe", "Freundeskreis", "Landesregierung",
    "Bundesregierung", "Bundeskanzler", "Bundeskanzleramt", "Landesamt", "Amtsgericht", "Obstbaum", "Obstsaft", "Obstgarten",
    "Saftpresse", "Gasherd", "Herdplatte", "Kaffeetasse", "Kaffeemaschine", "Kaffeekanne", "Teekanne", "Brotmesser", "Zahnarzt",
    "Zahnarztpraxis", "Zahnarzthelfer", "Zahnbürste", "Postbote", "Postkarte", "Briefkasten", "Briefträger", "Briefmarke",
    "Briefmarkensammlung", "Haustüren", "Haustürschlüssels", "Arbeitszeiten", "Blumenvasen", "Kinderwagens", "Computerspiele",
    "Briefmarkensammlungen", "Bundeskanzleramtes", "Obstbäume", "Gartengeräte", "HAUSTÜR", "STRASSENBAHN", "FUSSBALLPLATZ",
];

/// German words that no reader would let pass.
static WRONG: &[&str] = &[
    // the letter that links the parts is missing
    "Arbeitzeit", "Arbeitplatz", "Arbeitvertrag", "Versicherunggesellschaft", "Wohnungtür", "Sicherheitgurt", "Lebenmittel",
    "Lebenversicherung", "Vertragpartner", "Kapitäntisch", "Vorstandzimmer", "Zeitungleser", "Bundregierung", "Bundkanzler",
    "Landregierung", "Freundkreis", "Amtgericht", "Wirtschaftprüfer", "Blumevase", "Kücheschrank", "Straßebahn", "Halletür",
    "Frauarzt", "Kindwagen", "Kartespiel", "Flascheöffner", "Briefmarkesammlung", "Lebensversicherunggesellschaft",
    // the wrong one, or one too many
    "Blumesvase", "Arbeitenzeit", "Haustürsschlüssel", "Hausestür", "Tischslampe", "Kaffeestasse", "Gartenstür", "Wassersflasche",
    "Winternmantel", "Regensjacke", "Autosfahrt", "Computersspiel", "Zahnsarzt", "Postsbote", "Obstesbaum", "Schulehof",
    "Kinderswagen", "Nachtstisch",
    // capital letters
    "haustür", "HausTür", "arbeitszeit", "gartenStuhl", "blumenvase", "fußball", "FußBall",
    // mistakes of the hand
    "Hausstür", "Hautür", "Gartnestuhl", "Blumenwase", "Kafeetasse", "Komputerspiel", "Wassserflasche", "Zanarzt", "Regenschrim",
    "Tischlanpe", "Autowerkstat", "Bundeskanzlr", "Geschenkpapir", "Brifkasten", "Müleimer", "Nachttich", "Spielplaz", "Öltankk",
    // double s where a sharp s is right
    "Strasse", "Strassenbahn", "Fussball",
    // parts that make no compound
    "Hausum", "Hausalt", "Gartenund", "Tischgeht", "Haust", "Hausa",
    // compounds the dictionary names as mistakes, with an ending too
    "Eimerschirm", "Eimerschirms", "Dampfkorb", "Müllsaft",
    // half words with a hyphen
    "Haus-tür", "Arbeits-zeit",
];

#[test]
fn two_hundred_german_compounds_are_judged() {
    assert!(RIGHT.len() >= 120 && WRONG.len() >= 80, "{} and {}", RIGHT.len(), WRONG.len());
    expect(&german(), RIGHT, WRONG);
}

#[test]
fn half_a_compound_is_right_beside_its_hyphen() {
    let d = german();
    for (word, before, after) in [
        ("Haus", false, true),
        ("Arbeits", false, true),
        ("Lebensversicherungs", false, true),
        ("schlüssel", true, false),
        ("sträucher", true, false),
        ("versicherungsvertrag", true, false),
    ] {
        assert_eq!(d.check_joined(word, before, after), Verdict::Right, "{word}");
    }
    // the same halves without the hyphen, or with a mistake in them
    for (word, before, after) in [
        ("Arbeits", false, false),
        ("schlüssel", false, false),
        ("arbeits", false, true),
        ("schlusel", true, false),
        ("Versichrungs", false, true),
    ] {
        assert_eq!(d.check_joined(word, before, after), Verdict::Wrong, "{word}");
    }
}

const WORDS: &str = "3\nfoo/C\nbar/C\nbaz\n";

#[test]
fn one_flag_allows_every_place() {
    let d = tiny("COMPOUNDFLAG C\nCOMPOUNDMIN 3\n", WORDS);
    expect(&d, &["foobar", "barfoo", "foobarfoo", "foofoo"], &["foobaz", "bazfoo", "fooba"]);
}

#[test]
fn begin_middle_and_end_are_kept_apart() {
    let d = tiny("COMPOUNDBEGIN B\nCOMPOUNDMIDDLE M\nCOMPOUNDEND E\n", "3\nfoo/B\nbar/M\nbaz/E\n");
    expect(&d, &["foobaz", "foobarbaz", "foobarbarbaz"], &["bazfoo", "barbaz", "foobar", "foofoobaz"]);
}

#[test]
fn a_part_has_the_least_length() {
    let dic = "3\nab/C\nfoo/C\nx/C\n";
    expect(&tiny("COMPOUNDFLAG C\n", dic), &["foofoo"], &["abfoo", "fooab", "xfoo"]);
    expect(&tiny("COMPOUNDFLAG C\nCOMPOUNDMIN 2\n", dic), &["abfoo", "fooab"], &["xfoo", "foox"]);
    expect(&tiny("COMPOUNDFLAG C\nCOMPOUNDMIN 1\n", dic), &["xfoo"], &["yfoo"]);
}

#[test]
fn a_compound_has_the_most_parts() {
    let d = tiny("COMPOUNDFLAG C\nCOMPOUNDWORDMAX 2\n", WORDS);
    expect(&d, &["foobar"], &["foobarfoo"]);
}

#[test]
fn suffixes_stand_at_the_end_and_prefixes_at_the_beginning() {
    let aff = "COMPOUNDFLAG C\nCOMPOUNDPERMITFLAG P\nSFX S Y 1\nSFX S 0 s .\nSFX T Y 1\nSFX T 0 t/P .\nPFX U Y 1\nPFX U 0 un .\nPFX V Y 1\nPFX V 0 ver/P .\n";
    let d = tiny(aff, "2\nfoo/CSTUV\nbar/CSTUV\n");
    expect(
        &d,
        &["foobars", "unfoobar", "unfoobars", "footbar", "fooverbar", "verfootbart"],
        &["foosbar", "foounbar"],
    );
}

#[test]
fn an_affix_can_forbid_compounds() {
    let aff = "COMPOUNDFLAG C\nCOMPOUNDFORBIDFLAG N\nSFX S Y 1\nSFX S 0 s/N .\nSFX T Y 1\nSFX T 0 t .\n";
    let d = tiny(aff, "2\nfoo/CST\nbar/CST\n");
    expect(&d, &["foos", "foobart"], &["foobars"]);
}

#[test]
fn a_word_only_for_compounds_is_wrong_alone() {
    let d = tiny("COMPOUNDFLAG C\nONLYINCOMPOUND O\nSFX S Y 1\nSFX S 0 s/O .\n", "2\nfoo/CO\nbar/CS\n");
    expect(&d, &["foobar", "barfoo", "bar"], &["foo", "bars"]);
}

#[test]
fn the_checks_between_two_parts() {
    expect(&tiny("COMPOUNDFLAG C\nCHECKCOMPOUNDDUP\n", WORDS), &["foobar", "foobarfoo"], &["foofoo", "barfoofoo"]);
    let dic = "3\nfoo/C\nBar/C\nopera/C\n";
    expect(&tiny("COMPOUNDFLAG C\nCHECKCOMPOUNDCASE\n", dic), &["foofoo"], &["fooBar"]);
    expect(&tiny("COMPOUNDFLAG C\n", dic), &["fooBar", "fooopera"], &[]);
    expect(&tiny("COMPOUNDFLAG C\nCHECKCOMPOUNDTRIPLE\n", dic), &["operafoo"], &["fooopera"]);
    let pattern = "COMPOUNDFLAG C\nCHECKCOMPOUNDPATTERN 1\nCHECKCOMPOUNDPATTERN oo o\n";
    expect(&tiny(pattern, dic), &["foofoo", "operaopera"], &["fooopera"]);
}

#[test]
fn a_usual_mistake_is_no_compound() {
    // szer + víz would be a compound of two words; the REP line says that it is szerviz, mistyped
    let aff = "COMPOUNDFLAG C\nREP 1\nREP í i\n";
    let dic = "3\nszer/C\nvíz/C\nszerviz\n";
    expect(&tiny(aff, dic), &["szervíz", "vízszer"], &[]);
    expect(&tiny(&format!("{aff}CHECKCOMPOUNDREP\n"), dic), &["vízszer", "szerviz"], &["szervíz"]);
}

#[test]
fn a_last_part_can_ask_for_a_capital_letter() {
    let d = tiny("COMPOUNDFLAG C\nFORCEUCASE U\n", "2\nfoo/C\nbaz/CU\n");
    expect(&d, &["foofoo", "Foobaz", "baz"], &["foobaz"]);
}

#[test]
fn compound_rules_make_numbers() {
    let d = crate::testkit::english();
    expect(
        &d,
        &["1st", "2nd", "10th", "11th", "12th", "21st", "22nd", "111th", "1000th", "101st"],
        &["1th", "11st", "2th", "22st", "st", "0nd"],
    );
    // zero or one, any number, flags of two letters
    let d = tiny("FLAG long\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE (aa)?(bb)*(cc)\n", "3\nx/aa\ny/bb\nz/cc\n");
    expect(&d, &["xz", "yz", "xyz", "xyyyz", "z"], &["xxz", "zy", "xy", "yxz"]);
}

#[test]
fn a_word_made_to_be_slow_is_not_judged_and_costs_little() {
    // every beginning of aaaa… is a part and nothing ends in b
    let words: Vec<String> = (1..=60).map(|n| format!("{}/C", "a".repeat(n))).collect();
    let d = tiny("COMPOUNDFLAG C\nCOMPOUNDMIN 1\nCHECKCOMPOUNDDUP\n", &format!("60\n{}\n", words.join("\n")));
    let word = format!("{}b", "a".repeat(98));
    let verdict = crate::testkit::within(std::time::Duration::from_secs(5), || d.check(&word));
    assert_ne!(verdict, Verdict::Right);
    assert_eq!(d.check(&"a".repeat(101)), Verdict::Unsure);
}

#[test]
fn a_word_of_the_list_can_forbid_compounds_behind_it() {
    let d = tiny("COMPOUNDFLAG C\nCOMPOUNDFORBIDFLAG N\n", "2\nfoo/CN\nbar/C\n");
    expect(&d, &["barfoo", "barbar", "foo"], &["foobar", "barfoobar"]);
}

#[test]
fn the_checks_hold_for_parts_of_one_letter() {
    let d = tiny("COMPOUNDFLAG C\nCOMPOUNDMIN 1\nCHECKCOMPOUNDTRIPLE\n", "2\na/C\nb/C\n");
    expect(&d, &["aa", "aab", "abba"], &["aaa", "baaab"]);
    let aff = "COMPOUNDFLAG C\nCOMPOUNDMIN 1\nCHECKCOMPOUNDPATTERN 1\nCHECKCOMPOUNDPATTERN cd e\n";
    let d = tiny(aff, "6\nx/C\nbcd/C\nxb/C\nc/C\nd/C\ne/C\n");
    expect(&d, &["xbcde", "xbcd"], &["bcde"]);
}
