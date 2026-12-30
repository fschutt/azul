use super::*;

#[test]
fn a_name_is_an_id_and_a_number_and_nothing_that_leads_elsewhere() {
    let id = "0123456789abcdef0123456789abcdef";
    for good in [format!("{id}.1"), format!("{id}.17"), format!("local-{id}.3")] {
        assert_eq!(Network::parse(&good).unwrap().as_str(), good);
    }
    for bad in [
        String::new(),
        ".".to_string(),
        "..".to_string(),
        id.to_string(),
        format!("{id}."),
        format!("{id}.0"),
        format!("{id}.01"),
        format!("{id}.+1"),
        format!("{id}.-1"),
        format!("{id}.1/.."),
        format!("{id}.1.2"),
        format!("{}.1", &id[1..]),
        format!("{}.1", id.to_uppercase()),
        format!("local-local-{id}.1"),
        format!("../{id}.1"),
        format!("{id}.99999999999999999999999"),
    ] {
        assert_eq!(Network::parse(&bad), None, "{bad}");
    }
}

#[test]
fn a_name_that_is_made_of_an_id_is_read_as_it_is() {
    for made in [Network::of(&[0xab; 16], 4), Network::of_none(&[1; 16], 1)] {
        assert_eq!(Network::parse(made.as_str()), Some(made));
    }
}
