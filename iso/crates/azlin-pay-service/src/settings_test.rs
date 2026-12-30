use super::*;

#[test]
fn an_empty_setting_is_a_missing_one() {
    let settings = Settings::these(&[("CLUSTER", " \n"), ("BASE_URL", " https://pay.example ")]);
    assert_eq!(settings.get("CLUSTER"), None);
    assert_eq!(settings.get("BASE_URL"), Some("https://pay.example"));
    let Err(Failed(why)) = settings.need("CLUSTER") else {
        panic!("it is empty");
    };
    assert_eq!(why, "the setting CLUSTER is missing");
}

#[test]
fn a_table_that_does_not_read_does_not_show_its_keys() {
    let cut = "{\"PROVIDER_STRIPE_SECRET_KEY\": \"rk_1\"";
    let settings = Settings::these(&[("PROVIDER_KEYS", cut)]);
    let Err(Failed(why)) = settings.table("PROVIDER_KEYS") else {
        panic!("the bracket is missing");
    };
    assert!(
        why.contains("PROVIDER_KEYS") && !why.contains("rk_1"),
        "{why}"
    );
    assert!(settings.table("PROVIDER_SETTINGS").unwrap().is_empty());
}
