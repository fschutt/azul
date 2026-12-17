use super::super::super::bug_classes::{generated, ir};
use super::*;

/// The wrapper class `emit_wrapper_class` produces for `name`, built from the real api.json.
fn wrapper_source(name: &str) -> String {
    let config = CodegenConfig::c_header();
    let app = app_factory_info(ir());
    let s = ir()
        .find_struct(name)
        .unwrap_or_else(|| panic!("{name} in api.json"));
    let mut b = CodeBuilder::new(&config.indent);
    emit_wrapper_class(&mut b, s, ir(), &config, app.as_ref());
    b.finish()
}

/// The helper class `emit_union_helper` produces for the tagged union `name`.
fn helper_source(name: &str) -> String {
    let config = CodegenConfig::c_header();
    let e = ir()
        .find_enum(name)
        .unwrap_or_else(|| panic!("{name} in api.json"));
    let mut b = CodeBuilder::new(&config.indent);
    emit_union_helper(&mut b, e, ir(), &config);
    b.finish()
}

/// `java/<name>.java` as `codegen all` wrote it.
fn generated_class(name: &str) -> String {
    generated(&format!("java/{name}.java"))
}

/// The text of the method whose declaration line contains `sig`, up to its closing brace.
fn method<'a>(src: &'a str, sig: &str) -> &'a str {
    let start = src
        .find(sig)
        .unwrap_or_else(|| panic!("no `{sig}` in:\n{src}"));
    let end = src[start..].find("\n    }\n").expect("method end") + start;
    &src[start..end]
}

#[test]
fn a_vec_of_tagged_unions_takes_their_raw_values() {
    let transforms = wrapper_source("StyleTransformVec");
    let of = method(
        &transforms,
        "public static StyleTransformVec of(AzStyleTransform.ByValue... items)",
    );
    assert!(of.contains("Structure.newInstance(AzStyleTransform.class).size()"), "{of}");
    assert!(of.contains("items[__i].write();"), "{of}");
    let elements = wrapper_source("SvgPathElementVec");
    method(
        &elements,
        "public static SvgPathElementVec of(AzSvgPathElement.ByValue... items)",
    );
    let strings = wrapper_source("StringVec");
    method(&strings, "public static StringVec of(java.lang.String... items)");
}

#[test]
fn a_borrowed_slice_comes_as_an_array_and_the_raw_slice_stays() {
    let node = wrapper_source("TessellatedSvgNode");
    let nodes = method(
        &node,
        "public static TessellatedSvgNode fromNodes(TessellatedSvgNode[] nodes)",
    );
    assert!(nodes.contains("Structure.newInstance(AzTessellatedSvgNode.class).size()"), "{nodes}");
    assert!(nodes.contains("nodes[__nodes_i].rawPointer().getByteArray(0, __nodes_sz)"), "{nodes}");
    assert!(nodes.contains("__nodes_ref.len = nodes.length;"), "{nodes}");
    assert!(nodes.contains("return fromNodes(__nodes_ref);"), "{nodes}");
    method(
        &node,
        "public static TessellatedSvgNode fromNodes(AzTessellatedSvgNodeVecRef.ByValue nodes)",
    );

    let image = wrapper_source("ImageRef");
    let null_image = method(
        &image,
        "public static ImageRef nullImage(long width, long height, int format, byte[] tag)",
    );
    assert!(null_image.contains("__tag_buf.write(0, tag, 0, tag.length);"), "{null_image}");
    assert!(null_image.contains("return nullImage(width, height, format, __tag_ref);"), "{null_image}");
}

#[test]
fn a_core_callback_and_its_data_come_as_a_typed_callback_and_an_object() {
    let image = wrapper_source("ImageRef");
    let typed = method(
        &image,
        "public static <T> ImageRef callback(AzulHostInvoker.RenderImageCallbackWithData<T> callback, T data)",
    );
    assert!(typed.contains("AzulHostInvoker.refanyCreate(data)"), "{typed}");
    assert!(
        typed.contains(
            "AzulHostInvoker.registerRenderImageCallback((Class<T>) data.getClass(), callback)"
        ),
        "{typed}"
    );
    assert!(
        typed.contains(
            "return callback(new RenderImageCallback(__cb.getPointer()).toCore(), new RefAny(__data.getPointer()));"
        ),
        "{typed}"
    );
    method(
        &image,
        "public static ImageRef callback(CoreRenderImageCallback callback, RefAny data)",
    );
}

#[test]
fn a_payload_comes_as_a_wrapper_object_or_as_the_wrappers_of_its_fields() {
    let helpers = helper_source("StyleTransform");
    method(
        &helpers,
        "public static AzStyleTransform.ByValue rotate(AzAngleValue.ByValue payload)",
    );
    let rotate = method(
        &helpers,
        "public static AzStyleTransform.ByValue rotate(AngleValue payload)",
    );
    assert!(
        rotate.contains(
            "AzAngleValue.ByValue __payload_raw = Structure.newInstance(AzAngleValue.ByValue.class, payload.rawPointer());"
        ),
        "{rotate}"
    );
    assert!(rotate.contains("return AzulNativeCss.AzStyleTransform_rotate(__payload_raw);"), "{rotate}");
    let translate = method(
        &helpers,
        "public static AzStyleTransform.ByValue translate(PixelValue x, PixelValue y)",
    );
    assert!(
        translate.contains("__payload.x = Structure.newInstance(AzPixelValue.class, x.rawPointer());"),
        "{translate}"
    );
    assert!(translate.contains("return AzulNativeCss.AzStyleTransform_translate(__payload);"), "{translate}");
    method(
        &helpers,
        "public static AzStyleTransform.ByValue translate(AzStyleTransformTranslate2D.ByValue payload)",
    );
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let row = generated_class("ListViewRow");
    let create = method(
        &row,
        "public static ListViewRow create(DomVec cells, AzPixelValueNoPercent height)",
    );
    assert!(create.contains("if (cells == null) throw new NullPointerException(\"cells\");"), "{create}");
    assert!(create.contains("if (!cells.__isOpen()) throw new IllegalStateException("), "{create}");
    assert!(create.contains("Structure.newInstance(AzListViewRow.class, __mem)"), "{create}");
    assert!(
        create.contains("AzulNativeVec.INSTANCE.AzDomVec_clone(cells.rawPointer())"),
        "{create}"
    );
    assert!(create.contains("__ov.cells.getPointer().write(0, __nb0, 0, __n0);"), "{create}");
    assert!(create.contains("AzulOptions.inOptionPixelValueNoPercent(height)"), "{create}");
    assert!(
        create.contains("__ov.height.getPointer().write(0, __nb1, 0, __nb1.length);"),
        "{create}"
    );
    let stored = create.find("__ov.cells.getPointer().write").expect("stored");
    let taken = create.find("if (__move0) cells.__consume();").expect("consumed");
    assert!(stored < taken, "the argument is closed after its bytes are stored:\n{create}");
    assert!(create.trim_end().ends_with("return new ListViewRow(__mem);"), "{create}");
}

#[test]
fn only_a_struct_without_a_create_of_its_own_is_built_from_its_fields() {
    let config = CodegenConfig::c_header();
    let row = ir().find_struct("ListViewRow").expect("ListViewRow in api.json");
    let fields = owning_record_shapes(row, ir(), &config).expect("a row builds from its fields");
    let names: Vec<&str> = fields.iter().map(|(f, _)| f.name.as_str()).collect();
    assert_eq!(names, ["cells", "height"]);
    for own in ["RibbonButton", "ListView"] {
        let s = ir().find_struct(own).expect("in api.json");
        assert!(owning_record_shapes(s, ir(), &config).is_none(), "{own} keeps its own create");
    }
}

/// The text between `from` and the first `to` after it.
fn between<'a>(src: &'a str, from: &str, to: &str) -> &'a str {
    let start = src.find(from).unwrap_or_else(|| panic!("no `{from}` in:\n{src}")) + from.len();
    let end = src[start..].find(to).unwrap_or_else(|| panic!("no `{to}` after `{from}` in:\n{src}")) + start;
    &src[start..end]
}

#[test]
fn an_owning_wrapper_registers_a_cleaner_action_that_holds_only_the_raw_pointer() {
    let tab = wrapper_source("RibbonTab");
    let action = between(&tab, "AzulCleaner.INSTANCE.register(this, () -> {", "});");
    assert!(action.contains("__guard.compareAndSet(false, true)"), "{action}");
    assert!(action.contains("AzRibbonTab_delete(__p)"), "{action}");
    assert!(!action.contains("this"), "the action must not capture the wrapper: {action}");
    assert!(!action.contains("ptr"), "the action must use its own copy of the pointer: {action}");
    assert!(tab.contains("final Pointer __p = ptr;"), "{tab}");
    assert!(tab.contains("if (owned && ptr != null) {"), "{tab}");
}

#[test]
fn an_owning_wrapper_has_no_finalizer_to_race_the_memory_of_old_jna() {
    for name in ["RibbonTab", "Dom", "StringVec", "App"] {
        let class = wrapper_source(name);
        assert!(!class.contains("finalize()"), "{name} still has a finalizer:\n{class}");
        assert!(class.contains("AzulCleaner.INSTANCE.register(this"), "{name}:\n{class}");
    }
}

#[test]
fn close_and_consume_flip_the_guard_the_cleaner_action_shares() {
    let tab = wrapper_source("RibbonTab");
    let close = method(&tab, "public void close()");
    assert!(close.contains("if (owned && __freed.compareAndSet(false, true)) AzulNativeWidgets.INSTANCE.AzRibbonTab_delete(ptr);"), "{close}");
    let consume = method(&tab, "void __consume()");
    assert!(consume.contains("closed = true;"), "{consume}");
    assert!(consume.contains("__freed.set(true);"), "{consume}");
    assert!(tab.contains("private final java.util.concurrent.atomic.AtomicBoolean __freed"), "{tab}");
}

#[test]
fn a_borrowed_wrapper_and_a_view_register_nothing() {
    let tab = wrapper_source("RibbonTab");
    assert!(tab.contains("static RibbonTab __borrow(Pointer ptr) { return new RibbonTab(ptr, false); }"), "{tab}");
    assert!(tab.contains("RibbonTab w = new RibbonTab(ptr, false); w.__parentOpen = parentOpen; return w; }"), "{tab}");
    assert!(tab.contains("RibbonTab(Pointer ptr) { this(ptr, true); }"), "{tab}");
}

#[test]
fn a_type_without_a_delete_has_neither_guard_nor_cleaner() {
    let info = wrapper_source("CallbackInfo");
    assert!(!info.contains("__freed"), "{info}");
    assert!(!info.contains("AzulCleaner"), "{info}");
    assert!(info.contains("CallbackInfo(Pointer ptr) { this.ptr = ptr; this.closed = false; this.owned = true; }"), "{info}");
}

#[test]
fn the_library_has_one_cleaner_for_every_owning_wrapper() {
    let mut out = String::new();
    emit_cleaner_file(&mut out, &CodegenConfig::c_header()).expect("the cleaner file");
    assert!(out.contains("AzulCleaner.java"), "{out}");
    assert!(out.contains("static final java.lang.ref.Cleaner INSTANCE = java.lang.ref.Cleaner.create();"), "{out}");
    assert_eq!(out.matches("Cleaner.create()").count(), 1, "{out}");
}
