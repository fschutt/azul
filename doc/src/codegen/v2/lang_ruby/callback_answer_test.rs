//! The engine gives a callback room for ONE answer of the type it waits for. The binding copied as
//! many bytes as the returned object has, so an answer of a larger type wrote past the end.

/// The block of `azul.rb` that calls the callables of `kind`.
fn invoker(kind: &str) -> String {
    let out = super::super::bug_classes::generated("azul.rb");
    let start = out
        .find(&format!("# {kind} invoker\n"))
        .unwrap_or_else(|| panic!("no invoker for {kind}"));
    let rest = &out[start..];
    rest[..rest.find("@_live_pins <<").expect("the block ends")].to_string()
}

#[test]
fn an_answer_is_written_only_when_it_is_the_type_the_engine_waits_for() {
    let layout = invoker("LayoutCallback");
    assert!(layout.contains("if _raw.is_a?(Native::AzDom)"), "{layout}");
    assert!(layout.contains("read_bytes(Native::AzDom.size)"), "{layout}");
    assert!(layout.contains("raise TypeError"), "{layout}");
    // a number is no Dom
    assert!(!layout.contains("write_int32"), "{layout}");
}

#[test]
fn an_enum_answer_is_a_number_and_nothing_else() {
    let click = invoker("ButtonOnClickCallback");
    assert!(click.contains("if ret.is_a?(Integer)"), "{click}");
    assert!(click.contains("out_ptr.write_int32(ret)"), "{click}");
    assert!(!click.contains("write_bytes"), "{click}");
    assert!(click.contains("raise TypeError"), "{click}");
}
