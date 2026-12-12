use serde_derive::Deserialize;

#[derive(Deserialize)]
struct Flag {
    #[serde(default = "crate::docgen::serde_defaults::yes")]
    on: bool,
}

#[test]
fn a_flag_that_the_file_does_not_set_is_on_and_one_that_it_sets_stays_as_set() {
    assert!(toml::from_str::<Flag>("").unwrap().on);
    assert!(toml::from_str::<Flag>("on = true").unwrap().on);
    assert!(!toml::from_str::<Flag>("on = false").unwrap().on);
}
