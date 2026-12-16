open Azul

let key : unit RefAny.key = RefAny.key "unit"

let doc_path =
  Filename.concat (Filename.dirname __FILE__)
    "../assets/spreadsheet.xhtml"

let css style dom = Dom.with_css dom style

let children kids dom = List.fold_left Dom.with_child dom kids

let error_dom message =
  let heading =
    Dom.create_div ()
    |> css
         "font-size:20px;font-weight:bold;color:#a61b1b;\
          margin-bottom:8px;"
    |> children [ Dom.p "XHTML load failed" ]
  in
  let detail =
    Dom.create_div ()
    |> css "font-size:13px;color:#5f2120;"
    |> children [ Dom.p message ]
  in
  Dom.body ~children:[ heading; detail ]
  |> css
       "display:flex;flex-direction:column;padding:24px;\
        background:#fdf2f2;"

let read_file path =
  In_channel.with_open_bin path In_channel.input_all

let layout () (_ : LayoutCallbackInfo.t) =
  match read_file doc_path with
  | exception Sys_error message -> error_dom message
  | src -> (
      match Xml.from_str src with
      | Ok xml -> Dom.create_from_parsed_xml xml
      | Error err -> error_dom (XmlError.to_string err))

let () =
  let data = RefAny.upcast key () in
  let layout = RefAny.lift key layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
