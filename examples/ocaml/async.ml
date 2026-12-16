open Azul

type map_state = {
  viewport : MapViewport.t;
  tiles : HttpClient.t;
  workers : ThreadPool.t;
}

let key : map_state RefAny.key = RefAny.key "map_state"

let zoom_button_style =
  "width: 30px; height: 30px; line-height: 30px; \
   text-align: center; background: white; color: #333333; \
   border: 1px solid #b0b0b0; border-radius: 6px; \
   margin-right: 6px; font-size: 18px; cursor: pointer;"

let title_style =
  "font-size: 17px; font-weight: bold; margin-right: 14px;"

let click =
  EventFilter.hover
    (HoverEventFilter.to_int HoverEventFilter.MouseUp)

let new_state () =
  let viewport = MapViewport.create_default () in
  MapViewport.set_centre_lat_deg viewport 48.2082;
  MapViewport.set_centre_lon_deg viewport 16.3738;
  MapViewport.set_zoom viewport 6.0;
  MapViewport.set_bearing_deg viewport 0.0;
  MapViewport.set_pitch_deg viewport 0.0;
  let config = HttpClientConfig.create () in
  { viewport;
    tiles = HttpClient.create ~config ();
    workers = ThreadPool.create (Unsigned.Size_t.of_int 4) }

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let on_click s callback dom =
  let data, f = RefAny.bind key s callback in
  Dom.with_callback dom click data f

let accessible name role dom =
  let info = AccessibilityInfo.named name role in
  Dom.with_accessibility_info dom info

let label text style = Dom.span ~css:style text

let zoom_button glyph name s callback =
  label glyph zoom_button_style
  |> on_click s callback
  |> accessible name AccessibilityRole.PushButton

let change_zoom s delta =
  let zoom = MapViewport.get_zoom s.viewport +. delta in
  let clamped = Float.max 1.0 (Float.min 14.0 zoom) in
  MapViewport.set_zoom s.viewport clamped;
  Update.RefreshDom

let on_zoom_in s (_ : CallbackInfo.t) = change_zoom s 1.0
let on_zoom_out s (_ : CallbackInfo.t) = change_zoom s (-1.0)

let on_map_mount s (_ : CallbackInfo.t) setup =
  let tiles = HttpClient.clone s.tiles in
  let workers = ThreadPool.clone s.workers in
  let setup = MapSetup.with_http_client setup tiles in
  let setup = MapSetup.with_thread_pool setup workers in
  MapSetup.with_max_in_flight setup (Unsigned.UInt32.of_int 8)

let subtitle zoom =
  Printf.sprintf "vector tiles over HTTPS   -   zoom %.0f" zoom

let layout s (_ : LayoutCallbackInfo.t) =
  let layer = MapTileLayer.create_default () in
  let credit = MapTileLayer.get_attribution layer in
  let map_dom =
    MapWidget.create ~layer ~theme:MapTheme.System
      ~viewport:s.viewport
      ~on_mount:(RefAny.bind key s on_map_mount)
      ()
    |> css "width: 100%; height: 100%;"
  in
  let header =
    Dom.create_div ()
    |> css
         "display: flex; flex-direction: row; \
          align-items: center; padding: 10px 14px; \
          background: #2f3b4f; color: white;"
    |> children
         [ label "Azul Maps" title_style;
           label
             (subtitle (MapViewport.get_zoom s.viewport))
             "font-size: 12px; color: #c7d0dc;" ]
  in
  let controls =
    Dom.create_div ()
    |> css
         "position: absolute; left: 12px; top: 12px; \
          display: flex; flex-direction: row;"
    |> children
         [ zoom_button "+" "Zoom in" s on_zoom_in;
           zoom_button "-" "Zoom out" s on_zoom_out ]
  in
  let frame =
    Dom.create_div ()
    |> css
         "flex-grow: 1; margin: 12px; border-radius: 14px; \
          overflow: hidden; border: 1px solid #c3cad4; \
          background: #dfe5ec; position: relative;"
    |> children [ map_dom; controls ]
  in
  let footer =
    label credit
      "padding: 6px 14px; background: #f7f9fb; \
       border-top: 1px solid #d3d9e2; color: #55606e; \
       font-size: 11px;"
  in
  Dom.body ~children:[ header; frame; footer ]
  |> css
       "display: flex; flex-direction: column; height: 100%; \
        margin: 0; padding: 0; background: #eef1f5; \
        font-family: sans-serif;"

let titled title width height window =
  WindowCreateOptions.update_window_state window (fun state ->
      FullWindowState.set_title state title;
      FullWindowState.update_size state (fun size ->
          let dimensions = LogicalSize.create width height in
          WindowSize.set_dimensions size dimensions))

let () =
  let data = RefAny.upcast key (new_state ()) in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  titled "Azul Maps" 900.0 620.0 window;
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
