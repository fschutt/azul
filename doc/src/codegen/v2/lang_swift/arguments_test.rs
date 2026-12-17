//! What the Swift binding offers for the arguments of the OpenGL program: a callback wrapper built
//! from a closure, and a borrowed slice taken as a native array.
//!
//! Each test reads the binding generated from the real api.json and looks for the signature that the
//! program in `examples/swift/opengl.swift` calls.

/// The whole single-file `azul.swift`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.swift")
}

/// The text of the class `<name>`: from its `class` line to the next closing brace in column 0.
fn class_body(name: &str) -> String {
    let src = generated();
    let head = format!("\npublic final class {}: ", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the Swift binding writes no class {}", name));
    let rest = &src[start + 1..];
    let end = rest.find("\n}\n").map(|i| i + 3).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// A callback wrapper that api.json builds from a function pointer takes a closure, as the window
/// options do with their layout callback: the closure handle goes into the `ctx` field of the value
/// the initializer makes. The closure throws when the return type has a value to answer with after
/// a failure (`Update`); `ImageRef` has none, so that closure stays non-throwing.
#[test]
fn callback_wrapper_is_built_from_a_closure() {
    let body = class_body("Callback");
    assert!(
        body.contains("public convenience init<T: AnyObject>(_ cb: @escaping (T, CallbackInfo) throws -> Update) {"),
        "no closure initializer on Callback"
    );
    assert!(
        body.contains("let __r: AzCallback = AzCallback_create(_Trampolines.CallbackType)"),
        "the initializer does not pass the trampoline"
    );
    assert!(
        body.contains("_ptr.pointer(to: \\AzCallback.ctx)!"),
        "the closure handle does not go into the ctx field"
    );
    assert!(
        !body.contains("public convenience init(_ cb: AzCallbackType)"),
        "the raw function pointer initializer is still there"
    );
    assert!(
        class_body("RenderImageCallback").contains(
            "public convenience init<T: AnyObject>(_ cb: @escaping (T, RenderImageCallbackInfo) -> ImageRef) {"
        ),
        "no closure initializer on RenderImageCallback, or one that throws"
    );
}

/// A read-only slice argument also takes a native array: bytes as `[UInt8]`, wrapper objects as
/// `[T]`. The method that takes the wrapper of the slice stays.
#[test]
fn slice_arguments_take_native_arrays() {
    let image = class_body("ImageRef");
    assert!(
        image.contains(
            "public static func nullImage(_ width: Int, height: Int, format: RawImageFormat, tag: [UInt8]) -> ImageRef {"
        ),
        "ImageRef.nullImage takes no native byte array"
    );
    assert!(
        image.contains("format: RawImageFormat, tag: U8VecRef) -> ImageRef {"),
        "ImageRef.nullImage lost the form that takes the slice wrapper"
    );
    let node = class_body("TessellatedSvgNode");
    assert!(
        node.contains("public static func fromNodes(_ nodes: [TessellatedSvgNode]) -> TessellatedSvgNode {"),
        "TessellatedSvgNode.fromNodes takes no native array"
    );
    assert!(
        node.contains("for (__k0, __e0) in nodes.enumerated() {"),
        "the nodes are not copied into one buffer"
    );
}
