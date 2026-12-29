use super::told;

#[test]
fn the_log_does_not_hold_the_code_of_a_sign_in() {
    assert_eq!(told("azdrive://done?code=4/0AX4XfWh&state=xyz"), "azdrive");
    assert_eq!(told("azdrive:done#access_token=ya29.a0"), "azdrive");
    assert_eq!(told("content://com.app.files/Payslip%20May.pdf"), "content");
    assert_eq!(told("4/0AX4XfWh"), "no scheme");
}
