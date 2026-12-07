use super::*;

#[test]
fn fill_template_fills_every_named_place() {
    let out = fill_template(
        "<h1>v$$version$$</h1><a href='$$UI_PATH$$/x'>$$version$$</a>",
        &[("version", "0.2.0"), ("UI_PATH", "/ui")],
    );
    assert_eq!(out, "<h1>v0.2.0</h1><a href='/ui/x'>0.2.0</a>");
}

#[test]
fn a_value_is_never_searched_for_places_again() {
    // release notes can hold anything, also the text of a place
    let out = fill_template(
        "$$releasenotes$$ and $$version$$",
        &[("releasenotes", "costs $$version$$ now"), ("version", "0.2.0")],
    );
    assert_eq!(out, "costs $$version$$ now and 0.2.0");
}

#[test]
fn a_place_without_a_value_and_a_lone_dollar_pair_stay_as_they_are() {
    assert_eq!(fill_template("a $$nobody$$ b", &[("x", "1")]), "a $$nobody$$ b");
    assert_eq!(fill_template("price $$ and $$x$$", &[("x", "1")]), "price $$ and 1");
    assert_eq!(fill_template("", &[]), "");
    assert_eq!(fill_template("no places", &[("x", "1")]), "no places");
}

/// The names of the places of the template, in the order they stand in it.
fn places_of(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(at) = rest.find("$$") {
        let after = &rest[at + 2..];
        if let Some(end) = after.find("$$") {
            let name = &after[..end];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(name.to_string());
                rest = &after[end + 2..];
                continue;
            }
        }
        rest = after;
    }
    out
}

#[test]
fn the_release_page_template_names_exactly_the_places_the_generator_fills() {
    let template = include_str!("../../templates/release-page.template.html");
    let wanted: std::collections::BTreeSet<String> = places_of(template).into_iter().collect();
    let source = include_str!("deploy.rs");
    let from = source
        .find("let main_html = fill_template(")
        .expect("the generator fills the template");
    let call = &source[from..from + source[from..].find("\n    );").expect("the call ends")];
    let filled: std::collections::BTreeSet<String> = call
        .split("(\"")
        .skip(1)
        .filter_map(|p| p.split('"').next())
        .filter(|n| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(str::to_string)
        .filter(|n| n != "release-page")
        .collect();
    assert!(wanted.contains("demos_section") && wanted.contains("releasenotes"));
    assert_eq!(wanted, filled, "a place of the template has no value, or a value has no place");
}

#[test]
fn the_release_page_template_has_the_sections_of_the_page_in_their_order() {
    let template = include_str!("../../templates/release-page.template.html");
    let mut last = 0;
    for id in [
        "id='releasenotes'",
        "id='demos'",
        "id='native-libraries'",
        "id='debug-libraries'",
        "id='linux-packages'",
        "id='bindings'",
        "id='language-bindings'",
        "id='docs-guide'",
        "id='agentic'",
        "id='statistics'",
        "id='license'",
        "id='source'",
    ] {
        let at = template.find(id).unwrap_or_else(|| panic!("the template has no {id}"));
        assert!(at > last, "{id} is out of order");
        last = at;
    }
    // under the Demos heading stands the section and nothing else
    assert!(template.contains("<h2 id='demos'>Demos</h2>\n              $$demos_section$$\n"));
}
