use super::*;

fn c(s: &str) -> Country {
    Country::parse(s).expect("a country code")
}

/// Two results of a real answer (2026-10-10), shortened: Finland's standard rate, one of its
/// reduced rates, Greece's standard rate.
const ANSWER: &str = "<env:Envelope xmlns:env=\"http://schemas.xmlsoap.org/soap/envelope/\">\
    <env:Header/><env:Body><ns0:retrieveVatRatesRespMsg \
    xmlns=\"urn:ec.europa.eu:taxud:tedb:services:v1:IVatRetrievalService:types\" \
    xmlns:ns0=\"urn:ec.europa.eu:taxud:tedb:services:v1:IVatRetrievalService\">\
    <additionalInformation/>\
    <vatRateResults><memberState>FI</memberState><type>REDUCED</type><rate><type>REDUCED_RATE\
    </type><value>13.5</value></rate><situationOn>2026-07-01+02:00</situationOn></vatRateResults>\
    <vatRateResults><memberState>FI</memberState><type>STANDARD</type><rate><type>DEFAULT</type>\
    <value>25.5</value></rate><situationOn>2026-07-01+02:00</situationOn></vatRateResults>\
    <vatRateResults><memberState>EL</memberState><type>STANDARD</type><rate><type>DEFAULT</type>\
    <value>24.0</value></rate><situationOn>2025-01-01+01:00</situationOn></vatRateResults>\
    </ns0:retrieveVatRatesRespMsg></env:Body></env:Envelope>";

#[test]
fn the_request_asks_for_all_27_on_the_day_with_greece_as_el() {
    let xml = request(Day::parse("2026-10-10").expect("a day"));
    let on = "<urn1:situationOn>2026-10-10</urn1:situationOn>";
    assert!(xml.contains(on));
    assert_eq!(xml.matches("<urn1:isoCode>").count(), 27);
    assert!(xml.contains("<urn1:isoCode>EL</urn1:isoCode>"));
    assert!(!xml.contains("<urn1:isoCode>GR</urn1:isoCode>"));
    let types = "urn:ec.europa.eu:taxud:tedb:services:v1:IVatRetrievalService:types";
    assert!(xml.contains(types));
    assert!(xml.contains("<urn:retrieveVatRatesReqMsg>"));
}

#[test]
fn the_answers_standard_rates_are_read_and_its_reduced_ones_left_out() {
    let rates = standard_rates(ANSWER);
    assert_eq!(rates, vec![(c("FI"), 255), (c("GR"), 240)]);
    assert!(standard_rates("not xml").is_empty());
}

#[test]
fn the_check_lists_only_what_disagrees_or_is_missing() {
    let day = Day::parse("2026-10-10").expect("a day");
    let mut tedb: Vec<(Country, u32)> = crate::rates::table_on(day);
    assert!(compare(day, &tedb).is_empty());
    // TEDB says Finland raised its rate, and it did not answer for Malta
    for (country, rate) in tedb.iter_mut() {
        if *country == c("FI") {
            *rate = 260;
        }
    }
    tedb.retain(|(country, _)| *country != c("MT"));
    let differences = compare(day, &tedb);
    assert_eq!(
        differences,
        vec![
            Difference {
                country: c("FI"),
                ours: Some(255),
                tedb: Some(260),
            },
            Difference {
                country: c("MT"),
                ours: Some(180),
                tedb: None,
            },
        ]
    );
}
