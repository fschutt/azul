use super::*;

#[test]
fn a_not_built_error_names_the_function_and_the_lane() {
    let error = ErpError::not_built("Registry::load", "L1");
    assert_eq!(error, ErpError::NotBuilt { what: "Registry::load", lane: "L1" });
    assert_eq!(error.to_string(), "Registry::load is not built yet (lane L1)");
}

#[test]
fn an_erp_error_is_a_std_error() {
    let error: Box<dyn std::error::Error> = Box::new(ErpError::not_built("x", "L2"));
    assert!(error.to_string().contains("lane L2"));
}
