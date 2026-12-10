//! A stub module that mirrors the real impls under the same names is not read for methods: the
//! real method, with its documentation and its argument names, is the one in api.json.

use super::extract_inherent_methods_from_items;

const SOURCE: &str = "
pub struct Space;
impl Space {
    /// Opens the space `name`.
    pub fn open(&self, name: String) -> u32 { 1 }
}
#[cfg(any(target_arch = \"wasm32\", not(feature = \"engine\")))]
mod stub {
    impl super::Space {
        pub fn open(&self, _name: String) -> u32 { 0 }
        pub fn only_in_the_stub(&self) {}
    }
}
";

#[test]
fn a_method_of_a_stub_module_does_not_shadow_the_real_one() {
    let file = syn::parse_file(SOURCE).expect("the source parses");
    let methods = extract_inherent_methods_from_items(&file.items);
    let space = &methods["Space"];
    let open: Vec<_> = space.iter().filter(|m| m.name == "open").collect();
    assert_eq!(open.len(), 1, "one `open`, not the real one and its stub");
    assert_eq!(open[0].args[0].name, "name");
    assert!(open[0].doc.iter().any(|line| line.contains("Opens the space")), "{:?}", open[0].doc);
    assert!(space.iter().all(|m| m.name != "only_in_the_stub"), "nothing of the stub is an API");
}

#[test]
fn a_module_without_the_gate_is_still_read() {
    let file = syn::parse_file(
        "pub struct T;\nmod inner { impl super::T { pub fn f(&self) {} } }\n",
    )
    .expect("the source parses");
    let methods = extract_inherent_methods_from_items(&file.items);
    assert!(methods["T"].iter().any(|m| m.name == "f"));
}
