//! What the D binding offers for the arguments of the OpenGL program: a callback wrapper built from a
//! function, and a borrowed slice taken as a native array.
//!
//! Each test reads the binding generated from the real api.json and looks for the signature that the
//! program in `examples/d/opengl.d` calls.

/// The whole single-file `azul.d`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.d")
}

/// The text of the struct `<name>`: from its `struct` line to the next closing brace in column 0.
fn struct_body(name: &str) -> String {
    let src = generated();
    let head = format!("\nstruct {}\n{{", name);
    let start = src
        .find(&head)
        .unwrap_or_else(|| panic!("the D binding writes no struct {}", name));
    let rest = &src[start + 1..];
    let end = rest.find("\n}\n").map(|i| i + 3).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// A callback wrapper that api.json builds from a function pointer takes a D function, as the window
/// options do with their layout callback: the handle of the function goes into the `ctx` field of
/// the value the constructor returns.
#[test]
fn callback_wrapper_is_built_from_a_function() {
    let body = struct_body("Callback");
    assert!(
        body.contains("static Callback opCall(T)(Update function(T, CallbackInfo) cb) if (is(T == class))"),
        "no function constructor on Callback"
    );
    assert!(
        body.contains("AzCallback __r = AzCallback_create(&_azulTrampoline_CallbackType);"),
        "the constructor does not pass the trampoline"
    );
    assert!(
        body.contains("auto __ctx = &__o._ptr().ctx;"),
        "the handle of the function does not go into the ctx field"
    );
    assert!(
        !body.contains("static Callback opCall(AzCallbackType cb)"),
        "the raw function pointer constructor is still there"
    );
    assert!(
        struct_body("RenderImageCallback").contains(
            "static RenderImageCallback opCall(T)(ImageRef function(T, RenderImageCallbackInfo) cb) if (is(T == class))"
        ),
        "no function constructor on RenderImageCallback"
    );
}

/// A read-only slice argument also takes a native array: bytes as `const(ubyte)[]`, handles as
/// `const(T)[]`. The method that takes the wrapper of the slice stays.
#[test]
fn slice_arguments_take_native_arrays() {
    let image = struct_body("ImageRef");
    assert!(
        image.contains(
            "static ImageRef nullImage(size_t width, size_t height, RawImageFormat format, const(ubyte)[] tag_)"
        ),
        "ImageRef.nullImage takes no native byte array"
    );
    assert!(
        image.contains("RawImageFormat format, U8VecRef tag_)"),
        "ImageRef.nullImage lost the form that takes the slice wrapper"
    );
    let node = struct_body("TessellatedSvgNode");
    assert!(
        node.contains("static TessellatedSvgNode fromNodes(const(TessellatedSvgNode)[] nodes)"),
        "TessellatedSvgNode.fromNodes takes no native array"
    );
    assert!(
        node.contains("auto __b0 = new AzTessellatedSvgNode[](nodes.length ? nodes.length : 1);"),
        "the nodes are not copied into one buffer"
    );
}
