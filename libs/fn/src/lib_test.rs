use super::*;

pub(crate) fn call(variables: &[(&str, &str)]) -> Call {
    Call {
        name: "checkout.begin".to_string(),
        function: "checkout_begin".to_string(),
        input: Value::Null,
        identity: Value::Null,
        hook: None,
        site: "shop.test".to_string(),
        version: 3,
        variables: variables.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(),
    }
}

#[test]
fn a_variable_that_the_function_does_not_have_is_an_error_with_its_name_and_no_empty_text() {
    let call = call(&[("PAY_KEY", "sk-1"), ("EMPTY", "")]);
    assert_eq!((variable!(call, "PAY_KEY"), variable!(call, "EMPTY")), (Ok("sk-1"), Ok("")));
    let Err(Failed(why)) = variable!(call, "HOOK_KEY") else { panic!("it has a value") };
    assert!(why.contains("HOOK_KEY") && why.contains("checkout.begin") && !why.contains("sk-1"), "{why}");
}

#[test]
fn a_call_that_is_printed_shows_the_names_of_its_variables_and_no_value() {
    let text = format!("{:?}", call(&[("PAY_KEY", "sk-1")]));
    assert!(text.contains("PAY_KEY") && !text.contains("sk-1"), "{text}");
}

#[test]
fn an_error_of_the_standard_library_is_one_for_the_log() {
    let read = || -> Result<u8, Wrong> { Ok("x7".parse::<u8>()?) };
    assert_eq!(read(), Err(Failed("invalid digit found in string".to_string())));
}
