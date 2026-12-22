//! The shared pieces of the File pages.

use super::*;

extern "C" fn nothing(_: RefAny, _: azul::callbacks::CallbackInfo) -> azul::callbacks::Update {
    azul::callbacks::Update::DoNothing
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn all(dom: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    texts(dom, &mut out);
    // the icons are nodes without words
    out.retain(|t| !t.is_empty());
    out
}

#[test]
fn a_row_says_its_title_and_its_detail_and_one_without_a_detail_says_the_title_alone() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = |title: &str| FileRow::create("description", title, RefAny::new(()), nothing as ButtonOnClickCallbackType);
    let dom = rows(vec![row("Budget 2027").with_detail("3 sheets"), row("Holidays").with_id("second".into())]);
    assert_eq!(all(&dom), ["Budget 2027", "3 sheets", "Holidays"]);
    let list = dom.children.as_ref();
    assert_eq!(list.len(), 2);
    assert!(list[1].root.has_id("second"));
    assert!(list.iter().all(|row| !row.root.callbacks.as_slice().is_empty()), "a click anywhere on the row");
}

#[test]
fn about_names_the_app_and_every_program_of_others_with_its_licence() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let info = AboutInfo { name: "AzTest", version: "1.2.3", summary: "A test.", license: "MIT", app_folder: "test" };
    let said = all(&about_app(&info, "info", "Copyright", &[("IronCalc 0.9.1", "MIT OR Apache-2.0"), ("azul", "MIT")]));
    for word in ["AzTest", "1.2.3", "IronCalc 0.9.1", "MIT OR Apache-2.0", "azul", "MIT"] {
        assert!(said.iter().any(|t| t == word), "{word} in {said:?}");
    }
}
