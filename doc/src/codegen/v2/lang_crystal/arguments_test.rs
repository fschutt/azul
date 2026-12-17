//! What the Crystal binding offers for the arguments of the OpenGL program: a callback wrapper built
//! from a closure, a borrowed slice taken as a native array, and a plain-data struct built from its
//! fields in one call.
//!
//! Each test reads the binding generated from the real api.json and looks for the signature that the
//! program in `examples/crystal/opengl.cr` calls.

/// The whole single-file `azul.cr`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.cr")
}

/// The text of the class `Azul::<name>`: from its `class` line to the next top-level `end`.
fn class_body(name: &str) -> String {
    let src = generated();
    let head = format!("class Azul::{} < ", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the Crystal binding writes no class Azul::{}", name));
    let rest = &src[start..];
    let end = rest.find("\nend\n").map(|i| i + 5).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// A callback wrapper that api.json builds from a function pointer takes a closure, as the window
/// options do with their layout callback: the closure handle goes into the `ctx` field of the value
/// the constructor returns.
#[test]
fn callback_wrapper_is_built_from_a_closure() {
    let body = class_body("Callback");
    assert!(
        body.contains("def self.new(cb : ::Proc(T, Azul::CallbackInfo, Azul::Update)) : Azul::Callback forall T"),
        "no closure constructor on Azul::Callback"
    );
    assert!(
        body.contains("__r = LibAzul.azCallback_create(Azul::Trampolines::CallbackType)"),
        "the constructor does not pass the trampoline"
    );
    assert!(
        body.contains("offsetof(LibAzul::AzCallback, @ctx)"),
        "the closure handle does not go into the ctx field"
    );
    assert!(
        !body.contains("def self.new(cb : LibAzul::AzCallbackType)"),
        "the raw function pointer constructor is still there"
    );
    let image = class_body("RenderImageCallback");
    assert!(
        image.contains(
            "def self.new(cb : ::Proc(T, Azul::RenderImageCallbackInfo, Azul::ImageRef)) : Azul::RenderImageCallback forall T"
        ),
        "no closure constructor on Azul::RenderImageCallback"
    );
}

/// A read-only slice argument also takes a native array: bytes as a `Slice` or an `Array`, wrapper
/// objects as any `Enumerable`. The method that takes the wrapper of the slice stays.
#[test]
fn slice_arguments_take_native_arrays() {
    let image = class_body("ImageRef");
    assert!(
        image.contains("tag : (::Slice(::UInt8) | ::Array(::UInt8))"),
        "ImageRef.null_image takes no native byte array"
    );
    assert!(
        image.contains("tag : Azul::U8VecRef"),
        "ImageRef.null_image lost the form that takes the slice wrapper"
    );
    let node = class_body("TessellatedSvgNode");
    assert!(
        node.contains("def self.from_nodes(nodes : ::Enumerable(Azul::TessellatedSvgNode)) : Azul::TessellatedSvgNode"),
        "TessellatedSvgNode.from_nodes takes no native array"
    );
    assert!(
        node.contains("__a0.len = ::LibC::SizeT.new(__items0.size)"),
        "the length of the buffer is not the number of nodes"
    );
}

/// A plain-data struct is built from every field in one call.
#[test]
fn plain_structs_have_a_memberwise_constructor() {
    assert!(
        class_body("SvgLine")
            .contains("def self.new(start : Azul::SvgPoint, end_ : Azul::SvgPoint) : Azul::SvgLine"),
        "no memberwise constructor on Azul::SvgLine"
    );
    assert!(
        class_body("StyleTransformTranslate2D").contains(
            "def self.new(x : Azul::PixelValue, y : Azul::PixelValue) : Azul::StyleTransformTranslate2D"
        ),
        "no memberwise constructor on Azul::StyleTransformTranslate2D"
    );
}
