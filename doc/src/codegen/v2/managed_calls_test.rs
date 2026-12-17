//! The calls the managed bindings (Go, C#, Haskell) take in the idiomatic form of their language.
//!
//! An OpenGL program needs five calls that the literal C layer only has in a raw form: the image
//! callback (`ImageRef::callback` takes the core form of a callback struct), the create callback of
//! the window options (a field that holds a callback), the bounds and the clock of a callback info
//! (a value type returned by a method), the borrowed slices (`U8VecRef`,
//! `TessellatedSvgNodeVecRef`) and the lists of tagged unions (`SvgPathElementVec`,
//! `StyleTransformVec`).
//!
//! The first two tests read the IR; the others read what `azul-doc codegen all` wrote to
//! `target/codegen`, one test per binding.

use super::{
    bug_classes::{generated, generated_tree, ir},
    managed_host_invoker::{callback_field_info, core_callback_arg, core_callback_info},
};

fn assert_contains(path: &str, text: &str, wanted: &[&str]) {
    let missing: Vec<&&str> = wanted.iter().filter(|w| !text.contains(**w)).collect();
    assert!(missing.is_empty(), "{path} lacks:\n{missing:#?}");
}

#[test]
fn the_core_form_of_a_callback_is_found_by_its_conversion() {
    let core = core_callback_info(ir(), "CoreRenderImageCallback").expect("core form");
    assert_eq!(core.wrapper, "RenderImageCallback");
    assert_eq!(core.to_core, "AzRenderImageCallback_toCore");
    assert!(core_callback_info(ir(), "RenderImageCallback").is_none());
    assert!(core_callback_info(ir(), "Dom").is_none());

    let create = ir()
        .functions_for_class("ImageRef")
        .find(|f| f.method_name == "callback")
        .expect("ImageRef::callback");
    let arg = create.args.iter().find(|a| a.name == "callback").expect("callback argument");
    assert!(core_callback_arg(create, arg, ir()).is_some());
    // The shadow C API is derived from `callback_info`: the argument keeps what the IR builder set.
    assert!(arg.callback_info.is_none(), "the core form is no callback argument of the C API");
    let data = create.args.iter().find(|a| a.name == "data").expect("data argument");
    assert!(core_callback_arg(create, data, ir()).is_none());
}

#[test]
fn a_field_that_holds_a_callback_is_found_by_its_type() {
    let option = callback_field_info(ir(), "OptionCallback").expect("an Option of a callback");
    assert_eq!(option.wrapper, "Callback");
    assert_eq!(option.option.as_deref(), Some("OptionCallback"));
    let plain = callback_field_info(ir(), "Callback").expect("a callback");
    assert_eq!(plain.wrapper, "Callback");
    assert!(plain.option.is_none());
    assert!(callback_field_info(ir(), "Dom").is_none());
    assert!(callback_field_info(ir(), "OptionDom").is_none());
}

#[test]
fn go_takes_a_function_a_slice_and_returns_wrappers() {
    let path = "go/wrappers.go";
    assert_contains(
        path,
        &generated(path),
        &[
            // the core form of a callback, a callback field, a value type returned
            "func ImageRefCallback(callback any, data any) *ImageRef",
            "func (self *WindowCreateOptions) SetCreateCallback(fn any)",
            "func (self *RenderImageCallbackInfo) GetBounds() *HidpiAdjustedBounds",
            "func (self *CallbackInfo) GetSystemTimeFn() *GetSystemTimeCallback",
            // the borrowed slices
            "func ImageRefNullImage(width uintptr, height uintptr, format AzRawImageFormat, tag any) *ImageRef",
            "func TessellatedSvgNodeFromNodes(nodes any) *TessellatedSvgNode",
            // the lists of tagged unions
            "func SvgPathElementVecFromList(items []AzSvgPathElement) *SvgPathElementVec",
            "func StyleTransformVecFromList(items []AzStyleTransform) *StyleTransformVec",
        ],
    );
    let path = "go/callbacks.go";
    assert_contains(
        path,
        &generated(path),
        &[
            "func azGoCoreRenderImageCallbackArg(v any) AzCoreRenderImageCallback",
            "return AzRenderImageCallback_toCore(azGoRenderImageCallbackArg(v))",
            "func azGoU8VecRefArg(v any) AzU8VecRef",
            "case []uint8:",
            "func azGoTessellatedSvgNodeVecRefArg(v any) AzTessellatedSvgNodeVecRef",
            "case []*TessellatedSvgNode:",
        ],
    );
}

#[test]
fn csharp_takes_a_delegate_an_array_and_returns_classes() {
    let path = "Azul.cs";
    assert_contains(
        path,
        &generated(path),
        &[
            "public static ImageRef Callback<T>(HostInvoker.RenderImageCallbackWithData<T> callback, T data) where T : class",
            "public void SetCreateCallback<T>(HostInvoker.CallbackWithData<T>? fn) where T : class",
            "public HidpiAdjustedBounds GetBounds()",
            ", byte[] tag)",
            "public static TessellatedSvgNode FromNodes(TessellatedSvgNode[] nodes)",
            "public static SvgPathElementVec FromList(params AzSvgPathElement[] items)",
            "public static StyleTransformVec FromList(params AzStyleTransform[] items)",
        ],
    );
}

#[test]
fn haskell_takes_a_handler_a_list_and_a_list_of_unions() {
    let api = generated_tree("haskell/src/Azul/Internal/Api", &["hs"]);
    let has = |wanted: &str| api.iter().any(|(_, text)| text.contains(wanted));
    for wanted in [
        // the core form is converted by the kind's own function: a handler in, a handle out
        "renderImageCallbackToCore :: (RenderImageCallbackHandler h0) => h0 -> IO CoreRenderImageCallback",
        "imageRefCallback :: (ToRefAny d1) => CoreRenderImageCallback -> d1 -> IO ImageRef",
        // a callback field
        "windowCreateOptionsSetCreateCallback :: (CallbackHandler h) => h -> WindowCreateOptions -> IO ()",
        // the borrowed slices
        "[Word8] -> IO ImageRef",
        "tessellatedSvgNodeFromNodes :: [TessellatedSvgNode] -> IO TessellatedSvgNode",
        // the lists of tagged unions
        "svgPathElementVecFromList :: [T.SvgPathElement] -> IO SvgPathElementVec",
        "styleTransformVecFromList :: [T.StyleTransform] -> IO StyleTransformVec",
    ] {
        assert!(has(wanted), "no module of Azul.Internal.Api has `{wanted}`");
    }
    let path = "haskell/src/Azul/Internal/Runtime.hs";
    assert_contains(path, &generated(path), &["withSliceArg ::", "withSliceOfArg ::"]);
}
