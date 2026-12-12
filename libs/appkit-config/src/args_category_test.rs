use super::*;

const SPEC: AppSpec = AppSpec {
    name: "AzTest",
    binary: "AzTest",
    summary: "a test app",
    screens: &["main", "settings"],
    files_help: "",
};

fn parse(args: &[&str]) -> Result<AppArgs, String> {
    AppArgs::parse(&SPEC, args.iter().copied())
}

#[test]
fn a_category_switch_names_the_category_the_settings_open_at() {
    assert_eq!(parse(&[]).unwrap().category, None);
    assert_eq!(parse(&["--category", "On-device AI"]).unwrap().category.as_deref(), Some("On-device AI"));
    assert_eq!(parse(&["--category=Shortcuts"]).unwrap().category.as_deref(), Some("Shortcuts"));
    assert_eq!(parse(&["--category", "  Mail "]).unwrap().category.as_deref(), Some("Mail"), "the name is trimmed");
}

#[test]
fn a_category_switch_needs_a_name() {
    assert!(parse(&["--category"]).is_err());
    assert!(parse(&["--category", "   "]).unwrap_err().contains("needs a name"));
}

#[test]
fn the_usage_lists_the_category_switch() {
    assert!(help(&SPEC).contains("--category <NAME>"));
}
