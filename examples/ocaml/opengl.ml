open Azul

type state = {
  mutable rotation_deg : float;
  mutable step_deg : float;
}

let key : state RefAny.key = RefAny.key "state"

let click =
  EventFilter.hover
    (HoverEventFilter.to_int HoverEventFilter.MouseUp)

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let on_click s callback dom =
  let data, f = RefAny.bind key s callback in
  Dom.with_callback dom click data f

let paragraph text =
  Dom.create_div () |> children [ Dom.p text ]

let button text s callback =
  paragraph text
  |> css
       "padding:6px 14px;margin-right:8px;background:#2d3f5e;\
        color:white;border:1px solid #4a6a9e;font-size:12px;\
        cursor:pointer;"
  |> on_click s callback

let on_rotate s _ =
  let turned = s.rotation_deg +. s.step_deg in
  s.rotation_deg <- Float.rem turned 360.0;
  Update.RefreshDom

let on_faster s _ =
  s.step_deg <- Float.min 90.0 (s.step_deg +. 5.0);
  Update.RefreshDom

let on_slower s _ =
  s.step_deg <- Float.max 5.0 (s.step_deg -. 5.0);
  Update.RefreshDom

let layout s (_ : LayoutCallbackInfo.t) =
  let title =
    paragraph "OpenGL Integration Demo"
    |> css "color:white;font-size:22px;margin-bottom:16px;"
  in
  let quad =
    Dom.create_div ()
    |> css
         (Printf.sprintf
            "width:160px;height:160px;background:#39c0ed;\
             border-radius:12px;\
             box-shadow:0px 0px 24px rgba(0,0,0,0.6);\
             transform:rotate(%.0fdeg);"
            s.rotation_deg)
  in
  let stage =
    Dom.create_div ()
    |> css
         "flex-grow:1;min-height:280px;border-radius:10px;\
          background:#222222;display:flex;align-items:center;\
          justify-content:center;margin-bottom:16px;"
    |> children [ quad ]
  in
  let readout =
    paragraph
      (Printf.sprintf "%.0f deg   step %.0f deg" s.rotation_deg
         s.step_deg)
    |> css "color:#9fb0c4;font-size:12px;"
  in
  let controls =
    Dom.create_div ()
    |> css "display:flex;flex-direction:row;align-items:center;"
    |> children
         [ button "Rotate" s on_rotate;
           button "Faster" s on_faster;
           button "Slower" s on_slower;
           readout ]
  in
  Dom.body ~children:[ title; stage; controls ]
  |> css
       "display:flex;flex-direction:column;height:100%;\
        padding:20px;background:#16213e;font-family:sans-serif;"

let () =
  let state = { rotation_deg = 0.0; step_deg = 15.0 } in
  let data = RefAny.upcast key state in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
