open Azul

type my_data_model = { mutable counter : int }

let model : my_data_model RefAny.key =
  RefAny.key "my_data_model"

let on_click (m : my_data_model) (_ : CallbackInfo.t) =
  m.counter <- m.counter + 1;
  Update.RefreshDom

let layout (m : my_data_model) (_ : LayoutCallbackInfo.t) =
  let label =
    Dom.p ~css:"font-size: 32px; margin: 0;"
      (Int.to_string m.counter)
  in
  let button =
    Dom.with_css
      (Button.create "Increase counter"
         ~on_click:(RefAny.bind model m on_click))
      "flex-grow: 1;"
  in
  Dom.body ~children:[ label; button ]

let () =
  let data = RefAny.upcast model { counter = 5 } in
  let layout = RefAny.lift model layout in
  let window = WindowCreateOptions.create ~layout () in
  let app_config = AppConfig.create () in
  let app = App.create ~data ~app_config () in
  App.run app window
