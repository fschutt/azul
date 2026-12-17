use super::super::super::bug_classes::{generated, ir};
use super::*;

/// The wrapper class `emit_wrapper` produces for `name`, built from the real api.json.
fn wrapper_source(name: &str) -> String {
    let config = CodegenConfig::c_header();
    let app = app_factory_info(ir());
    let s = ir()
        .find_struct(name)
        .unwrap_or_else(|| panic!("{name} in api.json"));
    let mut b = CodeBuilder::new(&config.indent);
    emit_wrapper(&mut b, s, ir(), app.as_ref(), &config);
    b.finish()
}

/// The class `name` as `codegen all` wrote it into `kotlin/Azul.kt`.
fn generated_class(name: &str) -> String {
    let all = generated("kotlin/Azul.kt");
    let head = format!("\nclass {name} internal constructor(");
    let start = all
        .find(&head)
        .unwrap_or_else(|| panic!("class {name} is not generated"));
    let end = all[start..].find("\n}\n").expect("class end") + start;
    all[start..end].to_string()
}

/// The helper object `emit_union_helper` produces for the tagged union `name`.
fn helper_source(name: &str) -> String {
    let e = ir()
        .find_enum(name)
        .unwrap_or_else(|| panic!("{name} in api.json"));
    let mut b = CodeBuilder::new(&CodegenConfig::c_header().indent);
    emit_union_helper(&mut b, e, ir());
    b.finish()
}

/// The member whose declaration contains `sig`, up to the blank line that follows it.
fn member<'a>(src: &'a str, sig: &str) -> &'a str {
    let start = src
        .find(sig)
        .unwrap_or_else(|| panic!("no `{sig}` in:\n{src}"));
    let end = src[start..].find("\n\n").map_or(src.len(), |e| e + start);
    &src[start..end]
}

#[test]
fn a_vec_of_tagged_unions_takes_their_raw_values() {
    let transforms = wrapper_source("StyleTransformVec");
    let of = member(
        &transforms,
        "@JvmStatic fun of(vararg items: AzStyleTransform.ByValue): StyleTransformVec",
    );
    assert!(of.contains("Structure.newInstance(AzStyleTransform::class.java).size()"), "{of}");
    assert!(of.contains("items[__i].write()"), "{of}");
    let elements = wrapper_source("SvgPathElementVec");
    member(
        &elements,
        "@JvmStatic fun of(vararg items: AzSvgPathElement.ByValue): SvgPathElementVec",
    );
    let strings = wrapper_source("StringVec");
    member(&strings, "@JvmStatic fun of(vararg items: kotlin.String): StringVec");
}

#[test]
fn a_borrowed_slice_comes_as_an_array_and_the_raw_slice_stays() {
    let node = wrapper_source("TessellatedSvgNode");
    let nodes = member(
        &node,
        "@JvmStatic fun fromNodes(nodes: Array<TessellatedSvgNode>): TessellatedSvgNode",
    );
    assert!(nodes.contains("Structure.newInstance(AzTessellatedSvgNode::class.java).size()"), "{nodes}");
    assert!(nodes.contains("nodes[__i].rawPointer().getByteArray(0, __nodes_sz)"), "{nodes}");
    assert!(nodes.contains("__nodes_ref.len = nodes.size.toLong()"), "{nodes}");
    assert!(nodes.contains("return fromNodes(__nodes_ref)"), "{nodes}");
    member(
        &node,
        "@JvmStatic fun fromNodes(nodes: AzTessellatedSvgNodeVecRef.ByValue): TessellatedSvgNode",
    );

    let image = wrapper_source("ImageRef");
    let null_image = member(
        &image,
        "@JvmStatic fun nullImage(width: Long, height: Long, format: Int, tag: ByteArray): ImageRef",
    );
    assert!(null_image.contains("__tag_buf.write(0, tag, 0, tag.size)"), "{null_image}");
    assert!(null_image.contains("return nullImage(width, height, format, __tag_ref)"), "{null_image}");
}

#[test]
fn a_core_callback_and_its_data_come_as_a_typed_callback_and_an_object() {
    let image = wrapper_source("ImageRef");
    let typed = member(
        &image,
        "@JvmStatic fun <T : Any> callback(callback: AzulHostInvoker.RenderImageCallbackWithData<T>, data: T): ImageRef",
    );
    assert!(typed.contains("val __data = AzulHostInvoker.refanyCreate(data)"), "{typed}");
    assert!(
        typed.contains("AzulHostInvoker.registerRenderImageCallback(data.javaClass, callback)"),
        "{typed}"
    );
    assert!(
        typed.contains(
            "return ImageRef.callback(RenderImageCallback(__cb.pointer).toCore(), RefAny(__data.pointer))"
        ),
        "{typed}"
    );
    member(
        &image,
        "@JvmStatic fun callback(callback: CoreRenderImageCallback, data: RefAny): ImageRef",
    );
}

#[test]
fn a_payload_comes_as_a_wrapper_object_or_as_the_wrappers_of_its_fields() {
    let helpers = helper_source("StyleTransform");
    member(
        &helpers,
        "@JvmStatic fun rotate(payload: AzAngleValue.ByValue): AzStyleTransform.ByValue",
    );
    let rotate = member(
        &helpers,
        "@JvmStatic fun rotate(payload: AngleValue): AzStyleTransform.ByValue {",
    );
    assert!(
        rotate.contains(
            "val __payload_raw = Structure.newInstance(AzAngleValue.ByValue::class.java, payload.rawPointer()) as AzAngleValue.ByValue"
        ),
        "{rotate}"
    );
    assert!(rotate.contains("return AzulNativeCss.AzStyleTransform_rotate(__payload_raw)"), "{rotate}");
    let translate = member(
        &helpers,
        "@JvmStatic fun translate(x: PixelValue, y: PixelValue): AzStyleTransform.ByValue {",
    );
    assert!(
        translate.contains(
            "__payload.x = Structure.newInstance(AzPixelValue::class.java, x.rawPointer()) as AzPixelValue"
        ),
        "{translate}"
    );
    assert!(translate.contains("return AzulNativeCss.AzStyleTransform_translate(__payload)"), "{translate}");
    member(
        &helpers,
        "@JvmStatic fun translate(payload: AzStyleTransformTranslate2D.ByValue): AzStyleTransform.ByValue",
    );
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let row = generated_class("ListViewRow");
    let create = member(
        &row,
        "@JvmStatic fun create(cells: DomVec, height: AzPixelValueNoPercent?): ListViewRow {",
    );
    assert!(
        create.contains("check(cells.__isOpen()) { \"argument is closed or already moved\" }"),
        "{create}"
    );
    assert!(
        create.contains(
            "val __ov = Structure.newInstance(AzListViewRow::class.java, __mem) as AzListViewRow; __ov.read()"
        ),
        "{create}"
    );
    assert!(
        create.contains("AzulNativeVec.AzDomVec_clone(cells.ptr).pointer.getByteArray(0, __n0)"),
        "{create}"
    );
    assert!(create.contains("__ov.cells.pointer.write(0, __nb0, 0, __n0)"), "{create}");
    assert!(create.contains("val __new1 = AzulOptions.inOptionPixelValueNoPercent(height)"), "{create}");
    assert!(create.contains("__ov.height.pointer.write(0, __nb1, 0, __nb1.size)"), "{create}");
    let stored = create.find("__ov.cells.pointer.write").expect("stored");
    let taken = create.find("if (__move0) cells.__consume()").expect("consumed");
    assert!(stored < taken, "the argument is closed after its bytes are stored:\n{create}");
    assert!(create.trim_end().ends_with("}"), "{create}");
    assert!(create.contains("return ListViewRow(__mem)"), "{create}");
}

#[test]
fn only_a_struct_without_a_create_of_its_own_is_built_from_its_fields() {
    let config = CodegenConfig::c_header();
    let row = ir().find_struct("ListViewRow").expect("ListViewRow in api.json");
    let fields = owning_record_create_fields(row, &[], ir(), &config)
        .expect("a row builds from its fields");
    let names: Vec<&str> = fields.iter().map(|(f, _)| f.name.as_str()).collect();
    assert_eq!(names, ["cells", "height"]);
    for own in ["RibbonButton", "ListView"] {
        let s = ir().find_struct(own).expect("in api.json");
        assert!(
            owning_record_create_fields(s, &[], ir(), &config).is_none(),
            "{own} keeps its own create"
        );
    }
}
