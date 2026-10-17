//! `azctl payments`' pure parts: where a provider's payment is shown, in memory.

use super::*;

#[test]
fn a_stripe_or_gocardless_payment_links_to_the_dashboard_of_the_environment_s_mode() {
    let objects = vec!["cs_test_a".to_string(), "pi_123".to_string()];
    assert_eq!(dashboard_url("trial", "stripe", None, &objects).as_deref(), Some("https://dashboard.stripe.com/test/payments/pi_123"));
    assert_eq!(dashboard_url("live", "stripe", None, &objects).as_deref(), Some("https://dashboard.stripe.com/payments/pi_123"));
    // a month of a plan names its own payment
    let gc = vec!["BRQ1".to_string(), "PM1".to_string()];
    assert_eq!(dashboard_url("trial", "gocardless", Some("PM2"), &gc).as_deref(), Some("https://manage-sandbox.gocardless.com/payments/PM2"));
    assert_eq!(dashboard_url("live", "gocardless", None, &gc).as_deref(), Some("https://manage.gocardless.com/payments/PM1"));
}

#[test]
fn a_provider_without_a_documented_link_to_one_payment_gets_none_made_up() {
    let objects = vec!["D-4-abc".to_string()];
    assert_eq!(dashboard_url("live", "dlocal", None, &objects), None);
    assert_eq!(dashboard_url("live", "ebanx", None, &["5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807".to_string()]), None);
    assert_eq!(dashboard_url("trial", "stripe", None, &["cs_test_only".to_string()]), None, "no payment yet");
}
