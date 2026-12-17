open Azul

type scene = {
  mutable rotation_deg : float;
  mutable fill_pending : TessellatedSvgNode.t option;
  mutable stroke_pending : TessellatedSvgNode.t option;
  mutable fill_buffer : TessellatedGpusvgNode.t option;
  mutable stroke_buffer : TessellatedGpusvgNode.t option;
  render : RenderImageCallback.t;
}

let key : scene RefAny.key = RefAny.key "scene"

let body_css =
  "background: linear-gradient(blue, black); padding: 10px;"

let image_css =
  "flex-grow: 1; border-radius: 50px; box-sizing: border-box; \
   box-shadow: 0px 0px 10px black;"

let button_css = "margin-top: 50px; margin-left: 50px;"

let dataset_path =
  Filename.concat (Filename.dirname __FILE__)
    "../assets/testdata.json"

let origin_x = 13.804483
let origin_y = 51.05274
let zoom = 50000.0
let shift = 700.0
let spread = 2.0

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let read_file path =
  In_channel.with_open_bin path In_channel.input_all

let copied typ copy items =
  let array = Ctypes.CArray.of_list typ items in
  copy
    (Ctypes.CArray.start array)
    (Unsigned.Size_t.of_int (Ctypes.CArray.length array))

let width size =
  let pixels = Ctypes.getf size _az_physical_size_u32_blob_0 in
  Unsigned.Size_t.of_int (Unsigned.UInt32.to_int pixels)

let height size =
  let pixels = Ctypes.getf size _az_physical_size_u32_blob_1 in
  Unsigned.Size_t.of_int (Unsigned.UInt32.to_int pixels)

let released (image : ImageRef.t) =
  image.disposed <- true;
  image.raw

let null_image size =
  let empty = U8Vec.create () in
  let image =
    ImageRef.null_image (width size) (height size)
      RawImageFormat.R8 (U8Vec.as_ref_vec empty)
  in
  ignore (Sys.opaque_identity empty);
  image

let translate_center () =
  let offset = Ctypes.make az_style_transform_translate2_d in
  StyleTransformTranslate2D.set_x offset
    (PixelValue.percent 50.0);
  StyleTransformTranslate2D.set_y offset
    (PixelValue.percent 50.0);
  StyleTransform.translate offset

let rotate degrees =
  StyleTransform.rotate (AngleValue.deg degrees)

let transforms items =
  copied az_style_transform
    StyleTransformVec.copy_from_ptr items

let fill_transforms degrees =
  transforms [ translate_center (); rotate degrees ]

let stroke_transforms degrees = transforms [ rotate degrees ]

let draw texture node size color moves =
  ignore
    (Texture.draw_tesselated_svg_gpu_node texture
       (TessellatedGpusvgNode.clone node) size
       (ColorU.from_str color) moves)

let paint s gl size fill stroke =
  let texture =
    Texture.allocate_rgba8
      (GlContextPtr.clone gl) size
      (ColorU.from_str "#ffffffef")
  in
  Texture.clear texture;
  draw texture fill size "#cc00cc"
    (fill_transforms s.rotation_deg);
  draw texture stroke size "#158DE3"
    (stroke_transforms s.rotation_deg);
  ignore (Texture.apply_fxaa texture);
  ImageRef.gl_texture texture

let render_texture s info_ptr =
  let info = Ctypes.(!@ info_ptr) in
  let bounds = RenderImageCallbackInfo.get_bounds info in
  let size = HidpiAdjustedBounds.get_physical_size bounds in
  let gl = RenderImageCallbackInfo.get_gl_context info in
  match gl, s.fill_buffer, s.stroke_buffer with
  | Some gl, Some fill, Some stroke ->
      released (paint s gl size fill stroke)
  | _ -> released (null_image size)

let layout s (_ : LayoutCallbackInfo.t) =
  let core =
    RenderImageCallback.to_core
      (RenderImageCallback.clone s.render)
  in
  let image =
    ImageRef.callback core (RefAny.upcast key s)
  in
  let button =
    Button.create "Button drawn on top of OpenGL!"
    |> css button_css
  in
  let picture =
    Dom.create_image image |> css image_css
    |> children [ button ]
  in
  Dom.body ~children:[ picture ] |> css body_css

let upload s gl =
  match s.fill_pending, s.stroke_pending with
  | Some fill, Some stroke ->
      let buffer node =
        TessellatedGpusvgNode.create ~node
          ~gl:(GlContextPtr.clone gl) ()
      in
      s.fill_buffer <- Some (buffer fill);
      s.stroke_buffer <- Some (buffer stroke);
      s.fill_pending <- None;
      s.stroke_pending <- None;
      true
  | _ -> false

let animate s _ =
  s.rotation_deg <- s.rotation_deg +. 1.0;
  TimerCallbackReturn.continue_and_refresh_dom ()

let start_timer s info =
  let data, callback = RefAny.bind key s animate in
  let timer =
    Timer.create ~data ~callback
      ~get_system_time_fn:(CallbackInfo.get_system_time_fn info)
      ()
  in
  CallbackInfo.add_timer info (TimerId.unique ()) timer

let startup_window s info_ptr =
  let info = Ctypes.(!@ info_ptr) in
  (match CallbackInfo.get_gl_context info with
   | Some gl when upload s gl -> start_timer s info
   | _ -> ());
  Update.DoNothing

let index json i =
  Json.get_index json (Unsigned.Size_t.of_int i)

let length json = Unsigned.Size_t.to_int (Json.len json)

let items json =
  List.filter_map (index json) (List.init (length json) Fun.id)

let number json = Option.bind json Json.as_float

let project x y =
  let scaled v origin =
    (((v -. origin) *. zoom) +. shift) *. spread
  in
  let point = SvgPoint.create_default () in
  SvgPoint.set_x point (scaled x origin_x);
  SvgPoint.set_y point (scaled y origin_y);
  point

let coordinate json =
  match number (index json 0), number (index json 1) with
  | Some x, Some y -> Some (project x y)
  | _ -> None

let line start finish =
  let segment = Ctypes.make az_svg_line in
  SvgLine.set_start segment start;
  SvgLine.set_end segment finish;
  SvgPathElement.line segment

let segments points =
  let rec go acc = function
    | a :: (b :: _ as rest) -> go (line a b :: acc) rest
    | _ -> List.rev acc
  in
  go [] points

let ring_path ring =
  let points = List.filter_map coordinate (items ring) in
  let elements = segments points in
  SvgPath.create
    ~items:
      (copied az_svg_path_element
         SvgPathElementVec.copy_from_ptr elements)
    ()

let polygon_rings entry =
  let polygons = Json.get_key entry "coordinates" in
  match Option.bind polygons (fun all -> index all 0) with
  | Some rings -> items rings
  | None -> []

let multi_polygon entry =
  let rings = List.map ring_path (polygon_rings entry) in
  SvgMultiPolygon.create ~rings:(SvgPathVec.of_list rings) ()

let multi_polygons () =
  match Json.parse (read_file dataset_path) with
  | Ok dataset -> List.map multi_polygon (items dataset)
  | Error _ ->
      prerr_endline "Error parsing JSON";
      []

let joined nodes =
  let raw =
    List.map (fun (n : TessellatedSvgNode.t) -> n.raw) nodes
  in
  let array =
    Ctypes.CArray.of_list az_tessellated_svg_node raw
  in
  let slice = Ctypes.make az_tessellated_svg_node_vec_ref in
  Ctypes.setf slice az_tessellated_svg_node_vec_ref_field_ptr
    (Ctypes.to_voidp (Ctypes.CArray.start array));
  Ctypes.setf slice az_tessellated_svg_node_vec_ref_field_len
    (Unsigned.Size_t.of_int (Ctypes.CArray.length array));
  let node = TessellatedSvgNode.from_nodes slice in
  ignore (Sys.opaque_identity array);
  node

let tessellated_fill polygons =
  let style = SvgFillStyle.create_default () in
  joined
    (List.map
       (fun p -> SvgMultiPolygon.tessellate_fill p style)
       polygons)

let tessellated_stroke polygons =
  let style = SvgStrokeStyle.create_default () in
  SvgStrokeStyle.set_line_width style 4.0;
  joined
    (List.map
       (fun p -> SvgMultiPolygon.tessellate_stroke p style)
       polygons)

let new_scene polygons =
  { rotation_deg = 0.0;
    fill_pending = Some (tessellated_fill polygons);
    stroke_pending = Some (tessellated_stroke polygons);
    fill_buffer = None;
    stroke_buffer = None;
    render =
      azul_register_render_image_callback
        (RefAny.lift key render_texture) }

let maximized window =
  WindowCreateOptions.update_window_state window (fun state ->
      FullWindowState.update_flags state (fun flags ->
          WindowFlags.set_frame flags WindowFrame.Maximized))

let on_create (window : WindowCreateOptions.t) callback =
  Ctypes.setf window.raw
    az_window_create_options_field_create_callback
    (OptionCallback.some callback)

let () =
  let polygons = multi_polygons () in
  Printf.printf "parsed %d multipolygons!\n"
    (List.length polygons);
  let data = RefAny.upcast key (new_scene polygons) in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  maximized window;
  on_create window
    (azul_register_callback (RefAny.lift key startup_window));
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
